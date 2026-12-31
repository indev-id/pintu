// pintu: agents. What sits next to the servers and databases, how to put one there, and how to tell it what to guard.
import { html, attrs, raw, $, $$, on, api, post, busy, ago, dt, ic, field, opt } from './lib.js';
import { menu, codeBlock, sh, quoted } from './ui.js';
import { live, repaint } from './live.js';
import { finder } from './list.js';
import { S, isAdmin, kindIcon, kindName, page, head, empty, note, moreButton, copyLine, remove, isLocal, plainHttp } from './common.js';
import { each, byProvider } from './pick.js';

// ------------------------------------------------------------------ what an agent can guard
/** Quoted, when a database needs that. */
const pg = (s) => (/^[a-z_][a-z0-9_]*$/.test(s) ? s : `"${s.replace(/"/g, '""')}"`);
const ms = (s) => `[${s.replace(/]/g, ']]')}]`;
const my = (s) => (/^[a-z_][a-z0-9_]*$/i.test(s) ? s : `\`${s.replace(/`/g, '``')}\``);
const ONE = 'Each person gets an account of their own, for read, write or schema.';
const ALL = ['read', 'write', 'schema'];
const LEVELS = { read: ['Read', 'Look at the data, change nothing'], write: ['Write', 'Also add, change and delete data'], schema: ['Schema', 'Also make and change tables'] };
/** What the agent may do at AWS: make users under /pintu/ that can never do more than the boundary, and remove them again. */
const awsSetup = (v) => {
  const id = /^\d{12}$/.test(v.account) ? v.account : '123456789012', bucket = bucketOf(v), users = `arn:aws:iam::${id}:user/pintu`;
  return `aws iam create-policy --policy-name ${edge(v)} --policy-document '{
  "Version": "2012-10-17",
  "Statement": [{
    "Effect": "Allow",
    "Action": ["s3:GetBucketLocation", "s3:ListBucket", "s3:ListBucketMultipartUploads", "s3:GetObject", "s3:PutObject",
      "s3:DeleteObject", "s3:AbortMultipartUpload", "s3:ListMultipartUploadParts"],
    "Resource": ["arn:aws:s3:::${bucket}", "arn:aws:s3:::${bucket}/*"]
  }]
}'
aws iam create-user --user-name ${maker(v)}
aws iam put-user-policy --user-name ${maker(v)} --policy-name pintu --policy-document '{
  "Version": "2012-10-17",
  "Statement": [
    { "Effect": "Allow", "Action": ["iam:CreateUser", "iam:PutUserPolicy"], "Resource": "${users}/*",
      "Condition": { "StringEquals": { "iam:PermissionsBoundary": "arn:aws:iam::${id}:policy/${edge(v)}" } } },
    { "Effect": "Allow", "Action": ["iam:CreateAccessKey", "iam:DeleteAccessKey", "iam:DeleteUserPolicy", "iam:DeleteUser"], "Resource": "${users}/*" },
    { "Effect": "Allow", "Action": "iam:ListAccessKeys", "Resource": "${users}*" }
  ]
}'
aws iam create-access-key --user-name ${maker(v)}`;
};
/** A user of their own server that may only open this bucket. Whatever keys it makes can't do more either. */
const ownSetup = (v) => {
  const bucket = bucketOf(v), name = maker(v);
  return `cat > ${name}.json <<'END'
{
  "Version": "2012-10-17",
  "Statement": [{
    "Effect": "Allow",
    "Action": ["s3:GetBucketLocation", "s3:ListBucket", "s3:ListBucketMultipartUploads", "s3:GetObject", "s3:PutObject",
      "s3:DeleteObject", "s3:AbortMultipartUpload", "s3:ListMultipartUploadParts"],
    "Resource": ["arn:aws:s3:::${bucket}", "arn:aws:s3:::${bucket}/*"]
  }]
}
END
mc admin policy create files ${name} ${name}.json
PASSWORD=$(head -c 24 /dev/urandom | base64 | tr -d '+/')
echo "$PASSWORD" | mc admin user add files ${name}
mc admin policy attach files ${name} --user ${name}
echo "User: ${name}   Password: $PASSWORD"`;
};
const gcsSetup = (v) => {
  const bucket = bucketOf(v);
  return `AGENT=pintu-agent@$(gcloud config get-value project).iam.gserviceaccount.com
gcloud iam service-accounts create pintu-agent
gcloud storage buckets add-iam-policy-binding gs://${bucket} \\
  --member "serviceAccount:$AGENT" --role roles/storage.objectAdmin
gcloud storage hmac create "$AGENT"`;
};
const OWN = 'https://files.example.com:9000';
const own = (key, name) => ({
  key, kind: 's3', name, group: 'Files', text: KEYS, sample: 'invoices', levels: ['read', 'write'],
  needs: [BUCKET, ['endpoint', 'Its address', `For example: ${OWN}`, 'As people reach it, because they use their key there directly.'], FOLDER], secret: 'the name and the password of that user', flags: (v) => ({ tls: v.endpoint.startsWith('http://') ? 'off' : '' }),
  account: { title: `Make a user for the agent in ${name}`, lang: 'bash', where: 'Run this where the mc command works, for example inside of its container. The user can only open this bucket, and no key that it makes can do more. The last line shows its password once, for the next step.',
    first: ['Sign in as an admin. It asks for your password', (v) => `mc alias set files ${sh(v.endpoint || OWN)} YOUR-ADMIN`], code: ownSetup },
});
/** It goes into commands, so only what can be the name of a bucket. */
const bucketOf = (v) => (/^[a-z0-9][a-z0-9.-]{1,61}[a-z0-9]$/.test(v.bucket) ? v.bucket : 'acme-invoices');
const maker = (v) => `agent-${bucketOf(v)}`.slice(0, 64);
const edge = (v) => `pintu-${bucketOf(v)}`;
/** What storage needs to know: [name, label, placeholder, hint, may be left out]. */
const BUCKET = ['bucket', 'Bucket', 'For example: acme-invoices', 'Only its name, without s3:// or gs://.'];
const FOLDER = ['folder', 'Folder', 'For example: 2026/north/', 'The rest of the bucket then stays closed. With a / at the end.', true];
const KEYS = 'Each person gets a key of their own for one bucket, which is deleted afterwards.';
const THROUGH = 'People go through the agent, which keeps the key and opens only this bucket.';
const tries = (what) => () => `It asks for ${what}. What you paste stays on that machine: pintu never sees it. Then it looks into the bucket once, to see that the key works.`;
const FILES = { read: ['Read', 'List and download files'], write: ['Write', 'Also upload, replace and delete files'] };
/** What the agent needs in a cluster: a place for the accounts that it makes, and the roles that say what it may give. */
const clusterBase = `apiVersion: v1
kind: Namespace
metadata: { name: pintu }
---
apiVersion: v1
kind: ServiceAccount
metadata: { name: pintu-agent, namespace: pintu }
---
# Accounts for people, only in this namespace
apiVersion: rbac.authorization.k8s.io/v1
kind: Role
metadata: { name: pintu-agent, namespace: pintu }
rules:
- { apiGroups: [""], resources: [serviceaccounts], verbs: [create, delete] }
- { apiGroups: [""], resources: [serviceaccounts/token], verbs: [create] }
---
apiVersion: rbac.authorization.k8s.io/v1
kind: RoleBinding
metadata: { name: pintu-agent, namespace: pintu }
roleRef: { apiGroup: rbac.authorization.k8s.io, kind: Role, name: pintu-agent }
subjects: [{ kind: ServiceAccount, name: pintu-agent, namespace: pintu }]
---
# Counts only in the namespaces that you open for it
apiVersion: rbac.authorization.k8s.io/v1
kind: ClusterRole
metadata: { name: pintu-agent }
rules:
- { apiGroups: [rbac.authorization.k8s.io], resources: [rolebindings], verbs: [create, delete] }
- { apiGroups: [rbac.authorization.k8s.io], resources: [clusterroles], resourceNames: [view, edit, admin], verbs: [bind] }
---
# Only for a look at the whole cluster
apiVersion: rbac.authorization.k8s.io/v1
kind: ClusterRole
metadata: { name: pintu-agent-view }
rules:
- { apiGroups: [rbac.authorization.k8s.io], resources: [clusterrolebindings], verbs: [create, delete] }
- { apiGroups: [rbac.authorization.k8s.io], resources: [clusterroles], resourceNames: [view], verbs: [bind] }`;
const apply = (yaml) => `kubectl apply -f - <<'END'\n${yaml}\nEND`;
/** Let the agent give people access to these namespaces, and to no other. */
const openSpaces = (v) => (v.namespaces || 'shop').split(/[\s,]+/).filter(Boolean).map((n) => (n === '*'
  ? 'kubectl create clusterrolebinding pintu-agent-view --clusterrole=pintu-agent-view --serviceaccount=pintu:pintu-agent'
  : `kubectl create rolebinding pintu-agent -n ${sh(n)} --clusterrole=pintu-agent --serviceaccount=pintu:pintu-agent`)).join('\n');
/** For an agent that isn't in the cluster: the same rights, and a token that it can take along. */
const outsideSetup = (v) => `${apply(`${clusterBase}
---
apiVersion: v1
kind: Secret
type: kubernetes.io/service-account-token
metadata: { name: pintu-agent, namespace: pintu, annotations: { kubernetes.io/service-account.name: pintu-agent } }`)}
${openSpaces(v)}
# The authority of the cluster. Copy this file to the machine of the agent
kubectl -n pintu get secret pintu-agent -o jsonpath='{.data.ca\\.crt}' | base64 -d > ${sh((v.ca || '/etc/pintu/shop-ca.crt').split('/').at(-1))}
# The address, and the token for the next step
kubectl config view --minify -o jsonpath='{.clusters[0].cluster.server}{"\\n"}'
kubectl -n pintu get secret pintu-agent -o jsonpath='{.data.token}' | base64 -d; echo`;
const ROLES = { view: ['View', 'See what runs and read logs, but no secrets'], edit: ['Edit', 'Also change and restart things, and read secrets'], admin: ['Admin', 'Also decide who else may do what in there'] };
const at = (v, port) => (v.host ? (/:\d+$/.test(v.host) ? v.host : `${v.host}:${port}`) : `127.0.0.1:${port}`);
const mysql = (maria) => ({ lang: 'sql', where: 'Run this as root in the database.', code: (v) => `CREATE USER pintu_admin IDENTIFIED BY 'CHOOSE-A-PASSWORD';
GRANT CREATE USER, PROCESS ON *.* TO pintu_admin;
GRANT SELECT ON mysql.user TO pintu_admin;
GRANT ALL ON ${my(v.db || 'shop')}.* TO pintu_admin WITH GRANT OPTION;
GRANT ${maria ? 'CONNECTION ADMIN' : 'CONNECTION_ADMIN'} ON *.* TO pintu_admin;  -- to end open connections` });
const sqlUrl = (scheme, port, db) => (v) => `${scheme}://pintu_admin:PASSWORD@${at(v, port)}/${encodeURIComponent(v.db || db)}`;
/**
 * One entry is one card in the catalog, and brings its own form and steps. To guard something new, add it here.
 *   words   what people may type to find it      port, db, levels   which fields the form has
 *   account what pintu needs inside of it         url    what to paste when the agent asks for the address
 *           first: [title, command], for one that asks for something, because a paste would not survive that
 *   needs   more fields, which go into the command under the same names      secret   what the agent asks for
 *   ready  what to do at the provider, when it isn't a command      made   what that step is called
 *   means  what each level means, when it isn't about data                  inside   for an agent in the cluster itself
 */
const PROVIDERS = [
  { key: 'postgres', name: 'PostgreSQL', group: 'Databases', text: ONE, words: 'sql postgres rds aurora relational', sample: 'orders-db', port: 5432, db: 'orders', levels: ALL, url: sqlUrl('postgres', 5432, 'orders'),
    account: { lang: 'sql', where: 'Run this as a superuser, inside the database that you want to open. The account needs no superuser rights itself.', code: (v) => `CREATE ROLE pintu_admin LOGIN CREATEROLE PASSWORD 'CHOOSE-A-PASSWORD';
GRANT CONNECT ON DATABASE ${pg(v.db || 'orders')} TO pintu_admin WITH GRANT OPTION;
GRANT ALL ON SCHEMA public TO pintu_admin WITH GRANT OPTION;
GRANT ALL ON ALL TABLES IN SCHEMA public TO pintu_admin WITH GRANT OPTION;
GRANT ALL ON ALL SEQUENCES IN SCHEMA public TO pintu_admin WITH GRANT OPTION;
GRANT pg_signal_backend TO pintu_admin;  -- to end open connections

-- For tables that come later. Put in the role that makes your tables:
ALTER DEFAULT PRIVILEGES FOR ROLE THE_OWNER_OF_YOUR_TABLES IN SCHEMA public GRANT ALL ON TABLES TO pintu_admin WITH GRANT OPTION;
ALTER DEFAULT PRIVILEGES FOR ROLE THE_OWNER_OF_YOUR_TABLES IN SCHEMA public GRANT ALL ON SEQUENCES TO pintu_admin WITH GRANT OPTION;${v.levels.includes('schema') ? '\nGRANT THE_OWNER_OF_YOUR_TABLES TO pintu_admin WITH ADMIN OPTION;  -- for the level schema' : ''}` } },
  { key: 'mysql', name: 'MySQL', group: 'Databases', text: ONE, words: 'sql rds aurora relational percona', sample: 'shop-db', port: 3306, db: 'shop', levels: ALL, url: sqlUrl('mysql', 3306, 'shop'), account: mysql(false) },
  { key: 'mariadb', kind: 'mysql', name: 'MariaDB', group: 'Databases', text: ONE, words: 'sql mysql relational', sample: 'shop-db', port: 3306, db: 'shop', levels: ALL, url: sqlUrl('mysql', 3306, 'shop'), account: mysql(true) },
  { key: 'mssql', name: 'SQL Server', group: 'Databases', text: 'Each person gets a login of their own, for one database.', words: 'sql microsoft mssql azure relational tsql', sample: 'billing-db', port: 1433, db: 'billing', levels: ALL, url: sqlUrl('mssql', 1433, 'billing'),
    account: { lang: 'sql', where: 'Run this as an admin of the server, in sqlcmd or Management Studio.', code: (v) => { const all = v.levels.includes('schema'); return `USE master;
CREATE LOGIN pintu_admin WITH PASSWORD = 'CHOOSE-A-PASSWORD';
GRANT ALTER ANY LOGIN TO pintu_admin;
GRANT ALTER ANY CONNECTION, VIEW SERVER STATE TO pintu_admin;  -- to end open connections
GO
USE ${ms(v.db || 'billing')};
CREATE USER pintu_admin FOR LOGIN pintu_admin;
GRANT ALTER ANY USER TO pintu_admin;
GRANT SELECT, INSERT, UPDATE, DELETE TO pintu_admin WITH GRANT OPTION;${all ? '\n-- For the level schema. Repeat the last line for each other schema:\nGRANT REFERENCES, CREATE TABLE, CREATE VIEW TO pintu_admin WITH GRANT OPTION;\nGRANT ALTER ON SCHEMA::dbo TO pintu_admin WITH GRANT OPTION;' : ''}
GO`; } } },
  { key: 'mongodb', name: 'MongoDB', group: 'Databases', text: 'Each person gets a user of their own in one database.', words: 'nosql document mongo', sample: 'catalog', port: 27017, db: 'catalog', levels: ALL, url: (v) => `mongodb://pintu_admin:PASSWORD@${at(v, 27017)}/${encodeURIComponent(v.db || 'catalog')}?authSource=admin`,
    account: { lang: 'js', where: 'Run this in mongosh, signed in as an admin.', code: () => `use admin
db.createUser({
  user: "pintu_admin",
  pwd: "CHOOSE-A-PASSWORD",
  roles: ["userAdminAnyDatabase", "hostManager"]
})` } },
  { key: 'redis', name: 'Redis', group: 'Caches', text: 'Version 6 or newer. Each person gets a user of their own.', words: 'nosql key value cache session', sample: 'cache', port: 6379, levels: ['read', 'write'], url: (v) => `redis://default:PASSWORD@${at(v, 6379)}`, ready: 'Redis needs nothing extra when you use its own user default, with its password.' },
  { key: 'valkey', kind: 'redis', name: 'Valkey', group: 'Caches', text: 'Each person gets a user of their own.', words: 'nosql key value cache redis session', sample: 'cache', port: 6379, levels: ['read', 'write'], url: (v) => `redis://default:PASSWORD@${at(v, 6379)}`, ready: 'Valkey needs nothing extra when you use its own user default, with its password.' },
  { key: 'ssh', name: 'Linux server', group: 'Servers', text: 'Open a shell with a certificate that runs out. No keys are copied.', words: 'ssh shell terminal ubuntu debian vm host machine', sample: 'web-1' },
  { key: 'kubernetes', name: 'Kubernetes', group: 'Servers', text: 'Each person gets an account of their own, in the namespaces that you choose.', words: 'k8s k3s cluster kubectl eks gke aks openshift rancher helm pods containers', sample: 'shop-cluster', levels: ['view', 'edit', 'admin'], means: ROLES,
    needs: [['namespaces', 'Namespaces', 'For example: shop', 'Separate several with commas. A * is the whole cluster, only to look at.']],
    outside: [['url', 'Address of the cluster', 'For example: https://10.0.0.5:6443', 'As the agent reaches it. The next step shows it.'], ['ca', 'File with the authority of the cluster', 'For example: /etc/pintu/shop-ca.crt', 'On the machine of the agent. The next step makes it.']],
    how: (inside) => `${inside ? '' : 'It asks for the token. What you paste stays on that machine: pintu never sees it. '}It tries out whether it may do all of this, without leaving anything behind.`,
    account: { title: 'Say what the agent may do in the cluster', lang: 'bash', where: 'Run this as an admin of the cluster. The agent can then make accounts, and give them nothing but these roles in these namespaces. The last line shows its token.', code: outsideSetup,
      inside: { where: 'Run this as an admin of the cluster. The agent can then give people access to these namespaces, and to no other.', code: openSpaces } } },
  { key: 'logs', name: 'Log files', group: 'Logs', text: 'Read and follow log files, without a way into the server.', words: 'logs file nginx tail syslog', sample: 'nginx-logs' },
  { key: 's3', name: 'Amazon S3', group: 'Files', text: KEYS, words: 'aws bucket storage object files', sample: 'invoices', levels: ['read', 'write'],
    needs: [BUCKET, ['region', 'Region', 'For example: eu-central-1'], ['account', 'AWS account number', 'For example: 123456789012', '12 digits, at the top right in the AWS console.'], FOLDER], flags: (v) => ({ account: null, boundary: `arn:aws:iam::${v.account || '123456789012'}:policy/${edge(v)}` }), secret: 'the access key ID and the secret access key',
    account: { lang: 'bash', where: 'Run this in CloudShell, or wherever the aws command works as an admin. It makes a user that can only make keys for this bucket. The last line shows its key once, for the next step.', code: awsSetup } },
  { key: 'r2', kind: 's3', name: 'Cloudflare R2', group: 'Files', text: KEYS, words: 's3 bucket storage object files', sample: 'media', levels: ['read', 'write'],
    needs: [BUCKET, ['account', 'Cloudflare account number', 'For example: 0123456789abcdef0123456789abcdef', '32 letters and digits. It is in the address of your dashboard.']], secret: 'the token',
    ready: 'In the Cloudflare dashboard, open Manage account, Account API tokens, and create a custom token with the permission Account API Tokens, Edit. Under client IP address filtering, allow only the address of the agent: this token can make others with any right in the account.' },
  { key: 'b2', kind: 's3', name: 'Backblaze B2', group: 'Files', text: KEYS, words: 's3 bucket storage object files backup', sample: 'backups', levels: ['read', 'write'],
    needs: [BUCKET, FOLDER], secret: 'both parts of the key',
    account: { lang: 'bash', where: 'Run this with the command line of Backblaze, signed in with your master key. It shows the key ID and the key once, for the next step. This key can make others with any right in the account, so give it to nobody else.', code: () => 'b2 key create pintu-agent listKeys,writeKeys,deleteKeys,listBuckets' } },
  { key: 'spaces', kind: 's3', name: 'DigitalOcean Spaces', group: 'Files', text: KEYS, words: 's3 bucket storage object files', sample: 'assets', levels: ['read', 'write'],
    needs: [BUCKET, ['region', 'Region', 'For example: fra1']], secret: 'the token',
    ready: 'In the DigitalOcean control panel, open API, Tokens, and generate a token with custom scopes. Choose only spaces_key, with read, create, create_credentials and delete. Keys of DigitalOcean have no end of their own, so the agent has to be running to remove them in time.' },
  { key: 'linode', kind: 's3', name: 'Linode Object Storage', group: 'Files', text: KEYS, words: 's3 akamai bucket storage object files', sample: 'uploads', levels: ['read', 'write'],
    needs: [BUCKET, ['region', 'Region', 'For example: nl-ams', 'As it is called next to the bucket in Cloud Manager.']], secret: 'the token',
    ready: 'In Cloud Manager, open your name, API Tokens, and create a personal access token with Read/Write for Object Storage and No Access for everything else. Keys of Linode have no end of their own, so the agent has to be running to remove them in time.' },
  { key: 'gcs', kind: 's3', name: 'Google Cloud Storage', group: 'Files', text: THROUGH, words: 's3 gcp gcs google bucket storage object files', sample: 'reports', levels: ['read', 'write'],
    needs: [BUCKET, FOLDER], how: tries('the access key and its secret'),
    account: { lang: 'bash', where: 'Run this in Cloud Shell, in the project of the bucket. It makes a service account that can only open this bucket. The last line shows its key once, for the next step.', code: gcsSetup } },
  { key: 'hetzner', kind: 's3', name: 'Hetzner Object Storage', group: 'Files', text: THROUGH, words: 's3 bucket storage object files', sample: 'backups', levels: ['read', 'write'],
    needs: [BUCKET, ['region', 'Location', 'For example: fsn1', 'fsn1, nbg1 or hel1.'], FOLDER], how: tries('the access key and the secret key'), made: 'Make a key for the agent at Hetzner',
    ready: 'In the Hetzner console, open the project, then Security, S3 credentials, and generate credentials. They are shown only once. They open every bucket of that project, but the agent lets people only into this one.' },
  { ...own('minio', 'MinIO'), words: 's3 bucket storage object files self hosted own server' },
  { ...own('silo', 'Silo'), words: 's3 bucket storage object files self hosted own server minio' },
  { key: 'tcp', name: 'Any other port', group: 'Everything else', text: 'Opens the way to a program, like Grafana or an admin page.', words: 'tcp port web grafana http tunnel', sample: 'grafana' },
];
const provider = (key) => PROVIDERS.find((p) => p.key === key);
const picture = (p) => kindIcon({ kind: p.kind || p.key, brand: p.key });

// ------------------------------------------------------------------ all agents
const STATES = { on: 'Connected', off: 'Not connected', bare: 'Guards nothing yet' };
const states = (a) => [a.online ? 'on' : 'off', !a.guards.length && 'bare'].filter(Boolean);
const guarded = (a) => {
  if (!a.guards.length) return html`<span class="faint">Guards nothing yet</span>`;
  const more = a.guards.length - 5;
  return html`${a.guards.slice(0, 5).map((r) => html`<a class="chip" href="/resources/${r.id}">${kindIcon(r)}${r.name}</a>`)}${more > 0 ? html`<span class="chip">${more} more</span>` : ''}`;
};
const lastSeen = (a) => {
  if (a.online) return 'Connected';
  return html`<span class="warn">${a.last_seen_at ? `Gone since ${dt(a.last_seen_at)}` : 'Never connected'}</span>`;
};
const agentCard = (a) => {
  const about = a.active ? `${a.active} in use now` : a.version ? `Version ${a.version}` : `Added ${ago(a.created_at)}`;
  return html`<article class="card"><header><span class="live ${a.online ? 'up' : 'down'}" title="${a.online ? 'Connected' : 'Not connected'}"><span class="klogo plain h4">${ic('server')}</span></span>
      <div><h3><a class="cover" href="/resources?agent=${encodeURIComponent(a.name)}">${a.name}</a></h3><p>${lastSeen(a)}</p></div>${isAdmin() ? moreButton(`data-more="${a.id}"`, a.name) : ''}</header>
    <div class="tags">${guarded(a)}</div><footer><span>${about}</span>${isAdmin() ? html`<a class="btn sm ${a.guards.length ? '' : 'primary'}" href="/agents/guard?agent=${a.id}">${ic('plus')}Guard something</a>` : ''}</footer></article>`;
};
const removeAgent = (a) => remove(`/agents/${a.id}`, {
  title: `Remove ${a.name}?`, confirm: 'Remove agent',
  body: 'Everything it guards goes with it, and everyone loses their access to that. The program on the machine stays: remove it there with the installer and the word uninstall.',
});
export async function viewAgents({ root }) {
  const load = async () => {
    const [agents, resources] = await Promise.all([api('/agents'), api('/resources')]);
    return agents.map((a) => ({ ...a, guards: resources.filter((r) => r.agent_id === a.id && !r.gone) }));
  };
  const find = finder(root, {
    word: ['agent', 'agents'], search: 'Search agents and what they guard', text: (a) => `${a.name} ${a.version} ${a.guards.map((r) => `${r.name} ${kindName(r)}`).join(' ')}`,
    filters: [byProvider((a) => a.guards), { name: 'state', label: 'Any state', options: (l) => each(l, states, (a) => states(a).map((k) => STATES[k])), test: (a, v) => states(a).includes(v) }],
    none: empty('server', 'No agent yet', 'An agent is a small program next to your servers and databases. It makes the temporary accounts and removes them again.', isAdmin() ? html`<a class="btn primary" href="/agents/new">${ic('plus')}Set up the first one</a>` : ''),
  });
  on(root, 'click', '[data-more]', (_, b) => {
    const a = stop.data().find((x) => x.id === +b.dataset.more);
    menu(b, [{ label: 'See what it guards', icon: 'database', href: `/resources?agent=${encodeURIComponent(a.name)}` }, '-', { label: 'Remove agent', icon: 'trash', danger: true, act: () => removeAgent(a) }]);
  });
  const stop = await live(root, load, (list) => page(html`${head('Agents', 'They sit next to your servers and databases, make the temporary accounts and remove them. Passwords stay with them.')}
    ${find(list, (l) => html`<div class="cards">${l.map(agentCard)}</div>`)}`, [], isAdmin() && list.length ? html`<a class="btn primary" href="/agents/new">${ic('plus')}Add an agent</a>` : ''), { every: 30000 });
  return stop;
}

// ------------------------------------------------------------------ guides, step by step
/** One step. `state` is done, now or nothing. Its part can change while someone types in another one. */
const step = (n, title, text, body, state = '') => html`<li class="${state}" data-part="step-${n}"><span class="n">${state === 'done' ? ic('check') : n}</span><div><h2>${title}</h2>${text ? html`<p>${text}</p>` : ''}${body}</div></li>`;
const waiting = (title, text) => html`<div class="arrive"><i class="spin"></i><span><b>${title}</b><small>${text}</small></span></div>`;
const arrived = (pic, title, text) => html`<div class="arrive ok">${pic}<span><b>${title}</b><small>${text}</small></span></div>`;
const plainText = { autocomplete: 'off', autocapitalize: 'none', spellcheck: 'false' };
const mono = (s) => html`<span class="mono">${s}</span>`;
/** Look again every few seconds, on a page that waits until something shows up. */
function watch(stop, still) {
  const t = setInterval(() => { if (still()) stop.soon(); }, 4000);
  return () => { clearInterval(t); stop(); };
}

// ------------------------------------------------------------------ putting one on a machine
/** The commands for that, with a token in them. */
const inDocker = ({ token, server }, name, net) => {
  const on = sh(net || 'YOUR_DATABASE_NETWORK'), plain = plainHttp(server) ? ' --insecure' : '';
  return html`${codeBlock(`docker run --rm -it -v pintu-agent:/data --network ${on} \\\n  indevid/pintu agent join ${sh(server)} --name ${sh(name || 'docker-1')}${plain}`, 'bash', { title: '1. Connect it to this pintu. It asks for the token' })}
    ${copyLine(token, { label: 'Token', what: 'the token' })}
    ${codeBlock(`docker run -d --name pintu-agent --restart unless-stopped \\\n  --read-only --cap-drop ALL --security-opt no-new-privileges \\\n  -v pintu-agent:/data --network ${on} indevid/pintu agent run`, 'bash', { title: '2. Keep it running' })}`;
};
const onMachine = ({ token, server }, name) => {
  // The script brings the address along that is in the settings. Another one has to be said.
  const vars = `${server === S.me.base_url ? '' : `PINTU_URL=${sh(server)} `}${plainHttp(server) ? 'PINTU_INSECURE=1 ' : ''}${name ? `PINTU_NAME=${sh(name)} ` : ''}`;
  return html`${codeBlock(`curl -fsSL ${sh(`${server}/install.sh`)} | sudo ${vars}sh -s -- agent ${token}`, 'bash', { title: 'On that machine' })}
    <details class="adv"><summary>${ic('chevron')}Read the script before you run it</summary><div class="body">${codeBlock(`curl -fsSL ${sh(`${server}/install.sh`)} -o pintu-install.sh\nless pintu-install.sh\nsudo ${vars}sh pintu-install.sh agent ${token}`, 'bash', { title: 'The same, in three steps' })}</div></details>`;
};
/** The same as one file for a cluster. The agent joins by itself when it starts for the first time. */
const inCluster = ({ token, server }, name) => {
  const q = JSON.stringify, says = [['PINTU_JOIN_URL', q(server)], ['PINTU_NAME', q(name || 'cluster-1')], ...(plainHttp(server) ? [['PINTU_INSECURE', '"1"']] : [])];
  return html`${codeBlock(apply(`${clusterBase}
---
apiVersion: v1
kind: Secret
metadata: { name: pintu-join, namespace: pintu }
stringData: { token: ${q(token)} }
---
apiVersion: v1
kind: PersistentVolumeClaim
metadata: { name: pintu-agent, namespace: pintu }
spec: { accessModes: [ReadWriteOnce], resources: { requests: { storage: 1Gi } } }
---
apiVersion: apps/v1
kind: Deployment
metadata: { name: pintu-agent, namespace: pintu }
spec:
  replicas: 1
  strategy: { type: Recreate }
  selector: { matchLabels: { app: pintu-agent } }
  template:
    metadata: { labels: { app: pintu-agent } }
    spec:
      serviceAccountName: pintu-agent
      securityContext: { runAsNonRoot: true, runAsUser: 65532, runAsGroup: 65532, fsGroup: 65532, seccompProfile: { type: RuntimeDefault } }
      containers:
      - name: agent
        image: indevid/pintu:${S.me.version}
        args: [agent, run]
        env:
${says.map(([k, x]) => `        - { name: ${k}, value: ${x} }`).join('\n')}
        - { name: PINTU_JOIN_TOKEN, valueFrom: { secretKeyRef: { name: pintu-join, key: token } } }
        securityContext: { allowPrivilegeEscalation: false, readOnlyRootFilesystem: true, capabilities: { drop: [ALL] } }
        resources: { requests: { cpu: 10m, memory: 32Mi }, limits: { memory: 256Mi } }
        volumeMounts: [{ name: data, mountPath: /data }]
      volumes: [{ name: data, persistentVolumeClaim: { claimName: pintu-agent } }]`), 'bash', { title: 'Where kubectl works as an admin of the cluster' })}
    <p class="hint">It keeps its key and its settings on a small volume of 1 GB, from the default storage class of the cluster.</p>`;
};
const DOES = [
  html`Downloads one program, ${mono('/usr/local/bin/pintu')}, and checks that it is complete`, 'Connects it to this pintu, with a key that never leaves the machine',
  html`Starts it as the service ${mono('pintu-agent')}, with its own user that is not root`,
];
const machineName = (platform) => platform.replace('darwin', 'macOS').replace('linux', 'Linux').replace('-', ' on ');
/** The address to start with: the one of this pintu, unless only the machine it runs on gets there. */
const bestAddress = () => [S.me.base_url, location.origin].find((u) => !isLocal(u)) || S.me.base_url;
/** What to know about an address before it goes into a command. */
const addressNote = (server, way) => {
  if (isLocal(server)) return note('alert', way === 'kubernetes' ? html`Inside a cluster, <b>${server}</b> is the pod itself. Put the address or name here that the cluster reaches pintu at.` : way === 'docker' ? html`Inside a container, <b>${server}</b> is the container itself. When pintu runs on the same machine, <button type="button" class="linkish" data-url="${server.replace(/\/\/[^:/]+/, '//host.docker.internal')}">use host.docker.internal</button>.`
    : html`<b>${server}</b> only works when the agent runs on the same machine as pintu. For any other machine, put the address or name here that it reaches pintu at.`);
  return plainHttp(server) ? note('alert', html`This address has <b>no https</b>, so whoever is on the network in between can read along. Fine to try it out, not for real use.`) : '';
};

/** Where an agent can run: [key, name, a word about it]. */
const WAYS = [['linux', 'On the machine itself', 'As a service'], ['docker', 'In Docker', 'Next to your containers'], ['kubernetes', 'In Kubernetes', 'For a cluster and what runs in it']];

const goodUrl = (u) => /^https?:\/\/[a-z0-9.:[\]_-]+$/i.test(u);
export async function viewNew({ root }) {
  const v = { way: 'linux', name: '', net: '', url: bestAddress() };
  let made = null, before = [];
  on(root, 'click', '[data-make]', (_, b) => busy(b, async () => {
    if (v.name && !/^[a-z0-9][a-z0-9._-]{0,47}$/.test(v.name)) { $('[name=name]', root).focus(); throw new Error('Use small letters, digits and - for the name, like prod-1'); }
    v.url = v.url.replace(/\/+$/, '');
    if (!goodUrl(v.url)) { $('[name=url]', root).focus(); throw new Error('The address starts with https:// or http://, like https://pintu.example.com'); }
    before = (await api('/agents')).map((a) => a.id);
    made = await post('/agents/token');
    await stop.now();
  }));
  on(root, 'change', '[name=way]', (_, i) => { v.way = i.value; repaint(root); });
  on(root, 'click', '[data-url]', (_, b) => { v.url = b.dataset.url; $('[name=url]', root).value = v.url; repaint(root); });
  on(root, 'input', '.guide [type=text]', (_, i) => { v[i.name] = i.value.trim(); repaint(root); });

  const choose = (docker, cluster) => html`<div class="form-r" data-kept>
    ${field('Where does it run?', html`<select name="way">${WAYS.map(([k, label, text]) => html`<option value="${k}" data-note="${text}" ${raw(v.way === k ? 'selected' : '')}>${label}</option>`)}</select>`)}
    ${field(opt('Name of the agent'), html`<input ${attrs({ type: 'text', name: 'name', value: v.name, maxlength: 48, placeholder: docker ? 'For example: docker-1' : cluster ? 'For example: cluster-1' : 'The name of the machine', ...plainText })}>`)}
    ${docker ? field('Docker network of your databases', html`<input ${attrs({ type: 'text', name: 'net', value: v.net, maxlength: 80, placeholder: 'For example: shop_default', ...plainText })}>`, html`${mono('docker network ls')} shows them.`) : ''}</div>
    <div data-kept>${field(`Address of pintu, as ${cluster ? 'the cluster' : 'that machine'} reaches it`, html`<input ${attrs({ type: 'text', inputmode: 'url', name: 'url', value: v.url, maxlength: 200, placeholder: 'https://pintu.example.com', required: true, ...plainText })}>`, 'On a private network this can be a name or number that only counts there. It is used in the command, and for everything after it.')}</div><div data-part="about-url">${addressNote(v.url, v.way)}</div>`;
  const install = (docker, cluster) => {
    if (made && !goodUrl(v.url.replace(/\/+$/, ''))) return note('alert', 'The address starts with https:// or http://, like https://pintu.example.com');
    if (!made) return html`<div><button type="button" class="btn primary" data-make>Make the command</button></div>`;
    const more = docker || cluster ? '' : html`<ul class="does">${DOES.map((t) => html`<li>${ic('check')}<span>${t}</span></li>`)}</ul>
      <p class="hint">Without systemd, the installer tells you what to keep running yourself. For ${machineName(made.platform)} the program comes from this pintu, for other machines from the releases on GitHub.</p>`;
    const at = { token: made.token, server: v.url.replace(/\/+$/, '') };
    return html`<div class="stack">${docker ? inDocker(at, v.name, v.net) : cluster ? inCluster(at, v.name) : onMachine(at, v.name)}</div>${more}`;
  };
  const LOOK = { linux: 'sudo journalctl -u pintu-agent', docker: 'docker logs pintu-agent', kubernetes: 'kubectl -n pintu logs deploy/pintu-agent' };
  const arrival = (a) => {
    if (a) return arrived(ic('check'), a.online ? 'Connected' : 'Joined. It connects once it runs', a.version ? `Version ${a.version}` : 'Next, tell it what to guard.');
    if (made) return waiting('Waiting for the agent', html`This page notices by itself. Nothing after a minute? Look at ${mono(LOOK[v.way])}`);
    return html`<p>This page notices by itself when the agent is connected.</p>`;
  };
  const stop = await live(root, () => api('/agents'), (agents) => {
    const docker = v.way === 'docker', cluster = v.way === 'kubernetes', fresh = made && agents.find((a) => !before.includes(a.id));
    const how = !made ? 'You get a command with a token in it. The token works once, for one hour.' : docker ? 'Run both, on the machine where Docker runs.' : cluster ? 'One command sets it up, in a namespace of its own. It may do nothing in the others until you say so.' : 'One command does both. Paste it into the terminal of that machine.';
    return page(html`${head('Add an agent', `About two minutes. ${cluster ? 'You need kubectl, as an admin of the cluster.' : 'You need a terminal on the machine, and the right to use sudo there.'}`)}<ol class="guide">
      ${step(1, cluster ? 'Choose where it runs' : 'Choose the machine', html`The server that you want to open, or one that reaches your databases. One agent can guard many things. It calls pintu, so you don't open a port for it.`, choose(docker, cluster), made ? 'done' : 'now')}
      ${step(2, 'Install it and connect it', how, install(docker, cluster), fresh ? 'done' : made ? 'now' : '')}
      ${step(3, fresh ? `${fresh.name} is here` : 'It shows up here', '', arrival(fresh), fresh?.online ? 'done' : fresh ? 'now' : '')}
      ${step(4, 'Tell it what to guard', 'A database, the server itself, its logs. You choose one and get the exact steps for it.', fresh ? html`<div><a class="btn primary" href="/agents/guard?agent=${fresh.id}${v.way === 'linux' ? '' : `&way=${v.way}`}">Choose what it guards</a></div>` : '', fresh ? 'now' : '')}
    </ol>`, ['Add an agent']);
  });
  return watch(stop, () => made);
}

// ------------------------------------------------------------------ choosing what to guard
const both = async () => {
  const [agents, resources] = await Promise.all([api('/agents'), api('/resources')]);
  return { agents, here: resources.filter((r) => !r.gone) };
};
export async function viewGuard({ root }) {
  const at = new URLSearchParams(location.search), keep = new URLSearchParams(['agent', 'way'].filter((k) => at.has(k)).map((k) => [k, at.get(k)])).toString();
  const find = finder(root, {
    word: ['kind', 'kinds'], search: 'Search, like postgres or nginx', text: (p) => `${p.name} ${p.key} ${p.group} ${p.words}`,
    filters: [{ name: 'group', label: 'Every kind', options: (l) => each(l, (p) => p.group), test: (p, v) => p.group === v }],
  });
  const card = (p, n) => html`<article class="card to"><header>${picture(p)}<div><h3><a class="cover" href="/agents/guard/${p.key}${keep && `?${keep}`}">${p.name}</a></h3><p>${n ? `${n} here already` : 'None yet'}</p></div>${ic('chevron')}</header><p class="txt">${p.text}</p></article>`;
  return live(root, both, ({ agents, here }) => {
    const group = (l) => (g) => html`<div class="dgrp"><h2>${g}</h2></div><div class="cards">${l.filter((p) => p.group === g).map((p) => card(p, here.filter((r) => r.brand === p.key).length))}</div>`;
    return page(html`${head('What should it guard?', 'Choose one, and you get the exact steps for it.')}
      ${agents.length ? '' : note('alert', html`There is no agent yet that could do this. <a class="linkish" href="/agents/new">Add an agent first</a>`, 'lead')}
      ${find(PROVIDERS, (l) => [...new Set(l.map((p) => p.group))].map(group(l)))}`, ['Guard something']);
  });
}

// ------------------------------------------------------------------ telling the agent
const several = (s) => s.split(/[\s,]+/).filter(Boolean).join(',');
const files = (s) => s.split(',').map((f) => f.trim()).filter(Boolean).join(',');
/** The fields that this kind has, besides those that all have. */
const needsOf = (p, v) => [...(p.needs || []), ...(v.way === 'kubernetes' ? [] : p.outside || [])];
/** What to type on the machine of the agent. Long lines are split so that they can be read. */
function addCommand(p, v) {
  const parts = [`agent add --kind ${p.key}`, `--name ${sh(v.name || p.sample)}`];
  if (p.levels) parts.push(`--levels ${v.levels.join(',') || p.levels[0]}`);
  if (p.key === 'ssh') parts.push(`--levels ${sh(several(v.users) || 'deploy')}`, `--address ${sh(at(v, 22))}`);
  if (p.key === 'ssh' && v.record) parts.push('--record');
  if (p.key === 'logs') parts.push(`--files ${quoted(files(v.files) || '/var/log/nginx/*.log')}`);
  if (p.key === 'tcp') parts.push(`--address ${sh(v.host || '127.0.0.1:3000')}`);
  const more = { ...Object.fromEntries(needsOf(p, v).map(([name, , sample, , optional]) => [name, v[name] || (optional ? '' : sample.split(': ')[1])])), ...p.flags?.(v) };
  for (const [name, x] of Object.entries(more)) if (x) parts.push(`--${name} ${sh(name === 'namespaces' ? several(x) : x)}`);
  if (v.note) parts.push(`--note ${sh(v.note)}`);
  return parts.reduce((a, b) => (a.split('\n').at(-1).length + b.length > 62 ? `${a} \\\n  ${b}` : `${a} ${b}`));
}
const TITLE = { tcp: 'any other port', ssh: 'a Linux server', logs: 'log files' };

export async function viewGuardKind({ root, params }) {
  const p = provider(params.kind);
  if (!p) { root.innerHTML = String(page(empty('search', 'Not found', "pintu can't guard this yet.", html`<a class="btn" href="/agents/guard">See what it can guard</a>`))); return null; }
  const first = await both(), had = new Set(first.here.map((r) => r.id)), q = new URLSearchParams(location.search);
  const start = first.agents.find((a) => a.id === +q.get('agent')) || first.agents.find((a) => a.online) || first.agents[0];
  const v = { agent: start?.id, way: WAYS.some(([k]) => k === q.get('way')) ? q.get('way') : 'linux', name: '', host: '', db: '', users: '', files: '', note: '', bucket: '', region: '', account: '', endpoint: '', folder: '', namespaces: '', url: '', ca: '', record: true, levels: (p.levels || []).filter((l) => !['schema', 'admin'].includes(l)) };
  on(root, 'input', '.guide [type=text]', (_, i) => { v[i.name] = i.value.trim(); repaint(root); });
  on(root, 'change', '.guide [name=levels]', () => { v.levels = $$('.guide [name=levels]:checked', root).map((i) => i.value); repaint(root); });
  on(root, 'change', '.guide [name=agent]', (_, s) => { v.agent = +s.value; repaint(root); });
  on(root, 'change', '.guide [name=record]', (_, i) => { v.record = i.checked; repaint(root); });
  on(root, 'change', '.guide [name=way]', (_, i) => { v.way = i.value; repaint(root); });

  const THERE = { linux: 'sudo pintu', docker: 'docker exec -it pintu-agent pintu', kubernetes: 'kubectl -n pintu exec -it deploy/pintu-agent -- pintu' };
  const pintu = (command) => `${THERE[v.way]} ${command}`;
  const input = (name, label, placeholder, hint = '', maxlength = null) => field(label, html`<input ${attrs({ type: 'text', name, value: v[name], placeholder, maxlength, ...plainText })}>`, hint);
  const which = (agents) => (agents.length ? field('Which agent guards it?', html`<select name="agent">${agents.map((a) => html`<option value="${a.id}" data-note="${a.online ? 'Connected' : 'Not connected'}" ${raw(a.id === v.agent ? 'selected' : '')}>${a.name}</option>`)}</select>`)
    : note('alert', html`There is no agent yet. <a class="linkish" href="/agents/new">Add one first</a>`));
  const special = () => {
    if (p.key === 'ssh') return html`${input('users', 'Linux users that people may sign in as', 'For example: deploy, ubuntu', 'They have to exist there. Think twice about root.')}${input('host', opt('Address of the server'), 'The machine of the agent', 'Only when it is another machine, like 10.0.0.5.')}`;
    if (p.key === 'logs') return input('files', 'Which files', 'For example: /var/log/nginx/*.log', 'Separate several with commas. The star works in the last part.');
    if (p.key === 'tcp') return input('host', 'Address and port', 'For example: 127.0.0.1:3000', 'As the agent reaches it.');
    if (p.needs) return needsOf(p, v).map(([name, label, sample, hint, optional]) => input(name, optional ? opt(label) : label, sample, hint));
    const address = v.way === 'docker' ? [`For example: db:${p.port}`, 'In Docker this is the name of the container.'] : v.way === 'kubernetes' ? [`For example: db.shop:${p.port}`, 'In a cluster this is the service and its namespace.'] : [`127.0.0.1:${p.port}`, 'As the agent reaches it.'];
    return html`${input('host', opt('Address'), ...address)}${p.db ? input('db', 'Database', `For example: ${p.db}`) : ''}`;
  };
  const words = (l) => (p.means ? p.means[l] : p.needs ? FILES[l] : l === 'schema' && p.key === 'mongodb' ? [LEVELS[l][0], 'Also make and change collections'] : l === 'schema' && p.key === 'mssql' ? [LEVELS[l][0], 'Also change tables, procedures and triggers. Close to owning the server'] : LEVELS[l]);
  const levelTick = (l) => html`<label><input type="checkbox" name="levels" value="${l}" ${raw(v.levels.includes(l) ? 'checked' : '')}><span><b>${words(l)[0]}</b><small>${words(l)[1]}</small></span></label>`;
  const describe = (agents) => html`<div class="stack" data-kept><div class="form-r">${input('name', 'Name', `For example: ${p.sample}`, 'People see this and type it, so keep it short.', 48)}${which(agents)}${special()}
      ${input('note', opt('Note for people'), 'For example: orders and payments of the shop', '', 200)}</div>
    ${p.levels ? html`<div class="field"><span class="lbl">What may people ask for?</span><div class="ticks">${p.levels.map(levelTick)}</div></div>` : ''}
    ${p.key === 'ssh' ? html`<label class="switch"><input type="checkbox" name="record" ${raw(v.record ? 'checked' : '')}><span class="track"></span><span class="sw-t"><b>Record what people do there</b><small>Admins and auditors can look at it once someone is done. People see it before they connect.</small></span></label>` : ''}
    ${field('Where does this agent run?', html`<select name="way">${WAYS.map(([k, label, text]) => html`<option value="${k}" data-note="${text}" ${raw(v.way === k ? 'selected' : '')}>${label}</option>`)}</select>`, 'The commands below are for that.')}</div>`;
  const tell = (machine) => html`${codeBlock(pintu(addCommand(p, v)), 'bash', { title: `On ${machine}` })}${p.url ? copyLine(p.url(v), { label: 'Address', what: 'the address' }) : ''}
    ${p.key === 'logs' ? html`<p class="hint">The agent must be able to read the files. On Debian and Ubuntu it can read most of /var/log. Elsewhere: ${mono('sudo setfacl -m u:pintu-agent:r FILE')}</p>` : ''}`;
  const trust = (machine) => {
    const elsewhere = v.host && !/^(127\.|localhost)/.test(v.host);
    return elsewhere ? codeBlock(pintu('agent trust-ssh --print'), 'bash', { title: `On ${machine}. Put the line that it shows on ${v.host}, as TrustedUserCAKeys` }) : codeBlock(pintu('agent trust-ssh'), 'bash', { title: `On ${machine}` });
  };
  const arrival = (r, name) => (r ? html`${arrived(kindIcon(r), 'People can ask for it now', 'By the default rule. You choose who sees it and who approves.')}<div class="row wrap"><a class="btn primary" href="/resources/${r.id}">Open ${r.name}</a><a class="btn" href="/workspaces">Put it in a workspace</a></div>`
    : waiting(`Waiting for ${name || 'an agent'}`, html`Takes a few seconds after the agent said that it works. To try everything again: ${mono(pintu('agent check'))}`));

  const stop = await live(root, both, ({ agents, here }) => {
    const fresh = here.find((r) => !had.has(r.id)), name = agents.find((a) => a.id === v.agent)?.name, machine = v.way === 'kubernetes' ? 'the computer with kubectl' : name || 'the machine of the agent';
    const steps = [['Describe it', 'What you fill in here goes into the commands below. Nothing is saved, and no password is asked.', describe(agents), 'now']];
    const account = p.account && { ...p.account, ...(v.way === 'kubernetes' ? p.account.inside : null) };
    if (account) steps.push(p.needs ? [account.title || `Make a key for the agent at ${p.name}`, account.where, html`${account.first ? codeBlock(account.first[1](v), account.lang, { title: account.first[0] }) : ''}${codeBlock(account.code(v), account.lang, { title: account.first ? 'Then make the user' : 'On the command line' })}`]
      : [`Make an account for pintu in ${p.name}`, `${account.where} Choose a long password of letters and digits, and keep it for the next step.`, codeBlock(account.code(v), account.lang, { title: `In ${p.name}` })]);
    if (p.ready) steps.push([p.needs ? p.made || `Make a token for the agent at ${p.name}` : 'Have its password at hand', p.ready, '']);
    const how = p.how ? p.how(v.way === 'kubernetes') : p.needs ? `It asks for ${p.secret}. What you paste stays on that machine: pintu never sees it. Then it makes a key, uses it once and removes it, to see that everything works.` : p.url ? 'It asks for the address, which you paste with the real password in it. The password stays on that machine: pintu never sees it.' : 'It tries whether it works before it adds it.';
    steps.push(['Tell the agent', how, tell(machine)]);
    if (p.key === 'ssh') steps.push(['Let the server accept pintu', 'sshd then trusts the short certificates of this agent. Your own keys keep working.', trust(machine)]);
    steps.push([fresh ? `${fresh.name} is here` : 'It shows up here', '', arrival(fresh, name), fresh ? 'done' : '']);
    return page(html`<header class="ph big">${picture(p)}<div><h1>Guard ${TITLE[p.key] || p.name}</h1><p>${p.text}</p></div></header><ol class="guide">${steps.map((s, i) => step(i + 1, ...s))}</ol>`, [p.name]);
  });
  return watch(stop, () => !stop.data().here.some((r) => !had.has(r.id)));
}
