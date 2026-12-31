//! Kubernetes: a service account for one access, bound to one of the roles that every cluster has, in the namespaces that
//! are guarded. People talk to the cluster through the tunnel, encrypted from end to end: pintu can't read along.
//!
//! The accounts live in a namespace of their own. Whoever may change things in a guarded namespace can make tokens for the
//! accounts in there, so in the same one they could take over somebody else's.

use super::config::Guarded;
use anyhow::{anyhow, bail, ensure, Context, Result};
use base64::Engine;
use pintu_core::proto::{Credentials, Start};
use reqwest::{Method, StatusCode};
use serde_json::{json, Value};
use std::time::Duration;

/// What every pod finds there: who it is, and which authority the cluster has.
const POD: &str = "/var/run/secrets/kubernetes.io/serviceaccount";
/// The certificate of every cluster is good for this name.
const INSIDE: &str = "kubernetes.default.svc";
/// In every namespace, also in new ones.
const ALL: &str = "*";
/// Kubernetes gives out no token that ends sooner.
const SHORTEST: i64 = 600;

fn in_a_pod() -> bool {
    std::env::var_os("KUBERNETES_SERVICE_HOST").is_some()
}

/// The namespace for the accounts: the one of this agent, unless the settings say another.
fn home(r: &Guarded) -> String {
    if !r.home.is_empty() {
        return r.home.clone();
    }
    let own = if r.url.is_empty() { own_namespace() } else { String::new() };
    if own.is_empty() { "pintu".into() } else { own }
}
/// Where this agent runs, when that is in a cluster.
fn own_namespace() -> String {
    std::fs::read_to_string(format!("{POD}/namespace")).unwrap_or_default().trim().into()
}

/// host:port of the API. Without a url it is the cluster that this agent runs in.
pub fn address(r: &Guarded) -> Result<String> {
    if r.url.is_empty() {
        let var = |k: &str| std::env::var(k).with_context(|| format!("{}: set the url of the cluster, because this agent doesn't run inside of one", r.name));
        let host = var("KUBERNETES_SERVICE_HOST")?;
        let host = if host.contains(':') { format!("[{host}]") } else { host };
        return Ok(format!("{host}:{}", std::env::var("KUBERNETES_SERVICE_PORT_HTTPS").or_else(|_| var("KUBERNETES_SERVICE_PORT"))?));
    }
    let host = plain(&r.url)?;
    let has_port = host.rsplit_once(':').is_some_and(|(h, p)| p.parse::<u16>().is_ok() && (!h.contains(':') || h.ends_with(']')));
    Ok(if has_port { host.into() } else { format!("{host}:443") })
}

/// Without https:// and what comes after the port. The tunnel ends at the API itself, so a path can't work.
fn plain(url: &str) -> Result<&str> {
    let rest = url.strip_prefix("https://").context("the url of a cluster starts with https://")?;
    let host = rest.trim_end_matches('/');
    ensure!(!host.is_empty() && !host.contains(['/', '@', '?', '#', '$']), "the url of a cluster is only https://, a name and a port, like https://10.0.0.5:6443");
    Ok(host)
}

fn valid_namespace(s: &str) -> bool {
    !s.is_empty() && s.len() <= 63 && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') && !s.starts_with('-') && !s.ends_with('-')
}

pub fn verify(r: &Guarded) -> Result<()> {
    ensure!(!r.namespaces.is_empty(), "{}: set namespaces, like [\"shop\"]. [\"*\"] is the whole cluster", r.name);
    ensure!(r.namespaces.len() == 1 || !r.namespaces.iter().any(|n| n == ALL), "{}: \"*\" already is every namespace, so leave out the others", r.name);
    if let Some(bad) = r.namespaces.iter().find(|n| *n != ALL && !valid_namespace(n)) {
        bail!("{}: \"{bad}\" can't be a namespace", r.name);
    }
    let home = home(r);
    ensure!(valid_namespace(&home), "{}: \"{home}\" can't be a namespace", r.name);
    // The agent can keep the accounts somewhere else than where it runs itself.
    let own = own_namespace();
    // Whoever changes things there gets hold of accounts that rule the cluster, or of the agent itself.
    if let Some(n) = r.namespaces.iter().find(|n| [ALL, "kube-system", home.as_str(), own.as_str()].contains(&n.as_str())) {
        let what = if n == ALL { "the whole cluster".into() } else { format!("the namespace {n}") };
        ensure!(r.levels.iter().all(|l| l == "view"), "{}: in {what}, people can only have the level view. With more they could take over everything", r.name);
    }
    if r.url.is_empty() {
        ensure!(r.secret.is_empty() && r.tls_ca.is_empty(), "{}: set the url of the cluster too. Without one, it is the cluster that this agent runs in", r.name);
    } else {
        plain(&r.url).with_context(|| r.name.clone())?;
        ensure!(!r.secret.is_empty(), "{}: set secret, the token that the agent signs in with", r.name);
    }
    Ok(())
}

/// What people see next to the name.
pub fn shown(r: &Guarded) -> String {
    if r.namespaces.iter().any(|n| n == ALL) { "every namespace".into() } else { r.namespaces.join(", ") }
}
/// Where the accounts are, and what they are bound in. All of that is needed to find them again.
pub fn whereabouts(r: &Guarded) -> String {
    format!("{} in {}", r.namespaces.join(","), home(r))
}
/// The other way around: the namespaces, and where the accounts are.
pub fn told(whereabouts: &str) -> (Vec<String>, &str) {
    let (list, home) = whereabouts.split_once(" in ").unwrap_or(("", whereabouts));
    (list.split(',').filter(|n| !n.is_empty()).map(String::from).collect(), home)
}

/// Names in Kubernetes have no _.
fn dashed(account: &str) -> String {
    account.replace('_', "-")
}

struct Api {
    web: reqwest::Client,
    at: String,
    token: String,
    home: String,
    /// In base64, the way a kubeconfig wants it. Nothing when it is one that every computer trusts.
    authority: String,
    /// The name in the certificate.
    name: String,
}

struct Refused {
    status: StatusCode,
    why: String,
}

impl Api {
    fn new(r: &Guarded) -> Result<Api> {
        let at = address(r)?;
        let (token, pem, name) = if r.url.is_empty() {
            let read = |f: &str| std::fs::read_to_string(format!("{POD}/{f}")).with_context(|| format!("can't read {POD}/{f}. Does this pod have a service account?"));
            // Read every time, because the cluster puts a new one there every hour.
            (read("token")?.trim().to_string(), read("ca.crt")?, INSIDE.to_string())
        } else {
            let pem = if r.tls_ca.is_empty() { String::new() } else { std::fs::read_to_string(&r.tls_ca).with_context(|| format!("can't read {}", r.tls_ca))? };
            (r.filled(&r.secret)?.trim().to_string(), pem, at.rsplit_once(':').map_or("", |(h, _)| h).trim_matches(['[', ']']).to_string())
        };
        let mut web = reqwest::Client::builder().timeout(Duration::from_secs(6)).redirect(reqwest::redirect::Policy::none()).https_only(true).no_proxy().user_agent(concat!("pintu/", env!("CARGO_PKG_VERSION")));
        if !pem.is_empty() {
            web = web.tls_built_in_root_certs(false);
            for c in reqwest::Certificate::from_pem_bundle(pem.as_bytes()).context("the authority of the cluster is damaged")? {
                web = web.add_root_certificate(c);
            }
        }
        let authority = if pem.is_empty() { String::new() } else { base64::engine::general_purpose::STANDARD.encode(&pem) };
        Ok(Api { web: web.build()?, at, token, home: home(r), authority, name })
    }

    async fn call_as(&self, token: &str, method: Method, path: &str, body: Option<Value>) -> Result<std::result::Result<Value, Refused>> {
        let mut q = self.web.request(method, format!("https://{}{path}", self.at)).bearer_auth(token);
        if let Some(b) = body {
            q = q.json(&b);
        }
        let a = q.send().await.map_err(|e| {
            let why = format!("can't reach the cluster at {}: {}", self.at, reason(&e));
            // It may still do it later, and whoever cleans up has to know that.
            if e.is_timeout() { anyhow!(e.without_url()).context(why) } else { anyhow!(why) }
        })?;
        let status = a.status();
        let v: Value = serde_json::from_str(&a.text().await.map_err(|e| anyhow!(e.without_url()))?).unwrap_or_default();
        if status.is_success() {
            return Ok(Ok(v));
        }
        Ok(Err(Refused { status, why: v["message"].as_str().unwrap_or("no reason given").into() }))
    }
    async fn call(&self, method: Method, path: &str, body: Option<Value>) -> Result<std::result::Result<Value, Refused>> {
        self.call_as(&self.token, method, path, body).await
    }
    async fn post(&self, path: &str, body: Value) -> Result<Value> {
        self.call(Method::POST, path, Some(body)).await?.map_err(|x| x.error())
    }
    /// What is gone already is as good as deleted.
    async fn delete(&self, path: &str) -> Result<std::result::Result<(), Refused>> {
        Ok(match self.call(Method::DELETE, path, None).await? {
            Err(x) if x.status != StatusCode::NOT_FOUND => Err(x),
            _ => Ok(()),
        })
    }

    fn accounts(&self) -> String {
        format!("/api/v1/namespaces/{}/serviceaccounts", self.home)
    }
    /// The account, and nothing that a pod could pick up by itself.
    fn account(&self, name: &str, who: &str) -> Value {
        json!({ "apiVersion": "v1", "kind": "ServiceAccount", "metadata": about(name, who), "automountServiceAccountToken": false })
    }
    fn binding(&self, namespace: &str, name: &str, level: &str, who: &str) -> Value {
        json!({
            "apiVersion": "rbac.authorization.k8s.io/v1", "kind": if namespace == ALL { "ClusterRoleBinding" } else { "RoleBinding" }, "metadata": about(name, who),
            "roleRef": { "apiGroup": "rbac.authorization.k8s.io", "kind": "ClusterRole", "name": level },
            "subjects": [{ "kind": "ServiceAccount", "name": name, "namespace": self.home }],
        })
    }
}

impl Refused {
    fn error(self) -> anyhow::Error {
        anyhow!("Kubernetes refuses: {} ({})", self.why, self.status.as_u16())
    }
}

/// The innermost reason, without the address, which is said already.
fn reason(e: &reqwest::Error) -> String {
    let mut x: &dyn std::error::Error = e;
    while let Some(y) = x.source() {
        x = y;
    }
    x.to_string()
}

/// Whoever looks around in the cluster sees where it comes from.
fn about(name: &str, who: &str) -> Value {
    json!({ "name": name, "labels": { "app.kubernetes.io/managed-by": "pintu" }, "annotations": { "pintu/for": who } })
}

fn bindings(namespace: &str) -> String {
    let api = "/apis/rbac.authorization.k8s.io/v1";
    if namespace == ALL { format!("{api}/clusterrolebindings") } else { format!("{api}/namespaces/{namespace}/rolebindings") }
}

/// How long the token lives, in case nobody is there to delete the account.
fn seconds(left_ms: i64) -> i64 {
    match (left_ms / 1000).max(SHORTEST) {
        // Kubernetes takes exactly this for the token of a pod, and makes it last a year.
        3607 => 3608,
        s => s,
    }
}

pub async fn create(r: &Guarded, s: &Start, account: &str, c: &mut Credentials) -> Result<()> {
    let (k, name) = (Api::new(r)?, dashed(account));
    match k.call(Method::POST, &k.accounts(), Some(k.account(&name, &s.email))).await? {
        Err(x) if x.status == StatusCode::CONFLICT => return Err(super::guard::Taken(name).into()),
        a => a.map_err(Refused::error)?,
    };
    for n in &r.namespaces {
        k.post(&bindings(n), k.binding(n, &name, &s.level, &s.email)).await.with_context(|| n.clone())?;
    }
    let ask = json!({ "apiVersion": "authentication.k8s.io/v1", "kind": "TokenRequest", "spec": { "expirationSeconds": seconds(s.expires_at - pintu_core::now_ms()) } });
    let v = k.post(&format!("{}/{name}/token", k.accounts()), ask).await?;
    c.password = v["status"]["token"].as_str().filter(|t| !t.is_empty()).context("the cluster gave a strange answer, without a token")?.into();
    let first = r.namespaces.iter().find(|n| *n != ALL).cloned().unwrap_or_default();
    settled(&k, &c.password, &first).await;
    c.username = name;
    c.database = first;
    c.endpoint = k.name;
    c.certificate = k.authority;
    Ok(())
}

/// The cluster takes a moment until it knows about a new right. Whoever is faster would be turned away.
async fn settled(k: &Api, token: &str, namespace: &str) {
    let ask = json!({ "apiVersion": "authorization.k8s.io/v1", "kind": "SelfSubjectAccessReview", "spec": { "resourceAttributes": { "namespace": namespace, "verb": "list", "resource": "pods" } } });
    for _ in 0..20 {
        if let Ok(Ok(v)) = k.call_as(token, Method::POST, "/apis/authorization.k8s.io/v1/selfsubjectaccessreviews", Some(ask.clone())).await {
            if v["status"]["allowed"] == true {
                return;
            }
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
}

/// Without the account, its token opens nothing anymore. The rest is tried too when the cluster refuses one part, but not
/// when it doesn't answer: the agent tries all of it again later.
pub async fn remove(r: &Guarded, account: &str) -> Result<()> {
    let (k, name) = (Api::new(r)?, dashed(account));
    let mut done = k.delete(&format!("{}/{name}", k.accounts())).await?;
    for n in &r.namespaces {
        done = done.and(k.delete(&format!("{}/{name}", bindings(n))).await?);
    }
    done.map_err(Refused::error)
}

/// Tries everything that it will have to do, without leaving anything behind.
pub async fn check(r: &Guarded) -> Result<String> {
    let k = Api::new(r)?;
    let version = match k.call(Method::GET, "/version", None).await? {
        Ok(v) => v["gitVersion"].as_str().unwrap_or("").to_string(),
        Err(x) if x.status == StatusCode::UNAUTHORIZED => bail!("the cluster doesn't accept the token of this agent"),
        Err(x) => return Err(x.error()),
    };
    let setup = "The page Agents in pintu shows how to set that up, under Kubernetes";
    let name = format!("pintu-check-{}", pintu_core::random_token().chars().filter(char::is_ascii_alphanumeric).take(8).collect::<String>().to_lowercase());
    match k.call(Method::POST, &format!("{}?dryRun=All", k.accounts()), Some(k.account(&name, "a check"))).await? {
        Err(x) if x.status == StatusCode::NOT_FOUND => bail!("there is no namespace {} for the accounts. {setup}", k.home),
        Err(x) if x.status == StatusCode::FORBIDDEN => bail!("the agent may not make accounts in the namespace {}. {setup}", k.home),
        a => a.map_err(|x| x.error())?,
    };
    for n in &r.namespaces {
        for l in &r.levels {
            // The role for the whole cluster is another one, which can't give anything but a look.
            let (fix, role) = if n == ALL { ("kubectl create clusterrolebinding pintu-agent-view".into(), "pintu-agent-view") } else { (format!("kubectl create rolebinding pintu-agent -n {n}"), "pintu-agent") };
            match k.call(Method::POST, &format!("{}?dryRun=All", bindings(n)), Some(k.binding(n, &name, l, "a check"))).await? {
                Err(x) if x.status == StatusCode::NOT_FOUND => bail!("there is no namespace {n}"),
                Err(x) if x.status == StatusCode::FORBIDDEN => bail!("the agent may not give \"{l}\" in {}. As an admin of the cluster, let it:\n  {fix} --clusterrole={role} --serviceaccount={}:pintu-agent\n{setup}", if n == ALL { "the whole cluster".into() } else { format!("{n}, if there is such a namespace") }, k.home),
                a => a.map_err(|x| x.error())?,
            };
        }
    }
    let may = |verb: &'static str, group: &'static str, resource: &'static str, sub: &'static str, namespace: String| {
        let k = &k;
        async move {
            let ask = json!({ "apiVersion": "authorization.k8s.io/v1", "kind": "SelfSubjectAccessReview", "spec": { "resourceAttributes": { "namespace": namespace, "verb": verb, "group": group, "resource": resource, "subresource": sub } } });
            anyhow::Ok(k.post("/apis/authorization.k8s.io/v1/selfsubjectaccessreviews", ask).await?["status"]["allowed"] == true)
        }
    };
    ensure!(may("create", "", "serviceaccounts", "token", k.home.clone()).await?, "the agent may not make tokens in the namespace {}. {setup}", k.home);
    // Making something that it can't remove again would be worse than not making it.
    ensure!(may("delete", "", "serviceaccounts", "", k.home.clone()).await?, "the agent may not delete accounts in the namespace {}. {setup}", k.home);
    for n in &r.namespaces {
        let (what, at) = if n == ALL { ("clusterrolebindings", String::new()) } else { ("rolebindings", n.clone()) };
        ensure!(may("delete", "rbac.authorization.k8s.io", what, "", at).await?, "the agent may not take rights away again in {n}. {setup}");
    }
    Ok(format!("Kubernetes {version}"))
}

/// For the question on the command line: is there anything to ask about where the cluster is?
pub fn here() -> bool {
    in_a_pod()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cluster(namespaces: &[&str], levels: &[&str]) -> Guarded {
        let own = |l: &[&str]| l.iter().map(|s| s.to_string()).collect();
        Guarded { name: "shop".into(), kind: "kubernetes".into(), url: "https://10.0.0.5:6443".into(), secret: "x".into(), namespaces: own(namespaces), levels: own(levels), ..Default::default() }
    }

    #[test]
    fn nobody_gets_more_than_a_look_where_the_cluster_is_run() {
        assert!(verify(&cluster(&["shop", "shop-jobs"], &["view", "edit", "admin"])).is_ok());
        assert!(verify(&cluster(&["*"], &["view"])).is_ok() && verify(&cluster(&["kube-system"], &["view"])).is_ok());
        for bad in ["*", "kube-system", "pintu"] {
            assert!(verify(&cluster(&[bad], &["view", "edit"])).unwrap_err().to_string().contains("only have the level view"), "{bad}");
        }
        for bad in [&[][..], &["*", "shop"], &["Shop"], &["shop/../kube-system"], &["-shop"], &[""]] {
            assert!(verify(&cluster(bad, &["view"])).is_err(), "{bad:?}");
        }
        assert!(cluster(&["shop"], &["cluster-admin"]).check().is_err());
    }

    #[test]
    fn the_address_is_only_a_host_and_a_port() {
        let at = |url: &str| address(&Guarded { url: url.into(), ..cluster(&["shop"], &["view"]) });
        assert_eq!(at("https://10.0.0.5:6443/").unwrap(), "10.0.0.5:6443");
        assert_eq!(at("https://abc.eks.amazonaws.com").unwrap(), "abc.eks.amazonaws.com:443");
        assert_eq!(at("https://[fd00::1]").unwrap(), "[fd00::1]:443");
        for bad in ["http://10.0.0.5:6443", "10.0.0.5:6443", "https://rancher.example.com/k8s/clusters/c-1", "https://u:p@host", "https://"] {
            assert!(at(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn tokens_end_by_themselves() {
        assert_eq!(seconds(5_000), 600);
        assert_eq!(seconds(3_607_000), 3608);
        assert_eq!(seconds(7_200_000), 7200);
    }
}
