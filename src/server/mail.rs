//! How an email from pintu looks.
//!
//! Everything is inside the mail, also the pictures: who reads it may not reach pintu, and nothing is loaded from outside.
//! It is made of tables with the styles on every element, because Gmail and Outlook drop most of the rest. The style sheet
//! only adds what a mail program can do without: dark colors, and less space on a phone.

use super::notify::{About, Code, Message};

const FONT: &str = "-apple-system,BlinkMacSystemFont,'Segoe UI',Roboto,Helvetica,Arial,sans-serif";
const MONO: &str = "ui-monospace,SFMono-Regular,Menlo,Consolas,'Liberation Mono',monospace";
/// The same colors as in the web page, by the number of the person.
const FACES: [&str; 8] = ["#2563EB", "#7C3AED", "#BE185D", "#0F766E", "#C2410C", "#4F46E5", "#15803D", "#0E7490"];

const STYLE: &str = "
:root { color-scheme: light dark; supported-color-schemes: light dark; }
a[x-apple-data-detectors] { color: inherit !important; text-decoration: none !important; }
@media (max-width: 480px) { .page { padding: 20px 10px !important; } .in { padding-left: 20px !important; padding-right: 20px !important; } .digits { font-size: 32px !important; letter-spacing: 2px !important; } }
@media (prefers-color-scheme: dark) {
  .page { background: #0f0f10 !important; } .card { background: #191919 !important; } .card, .box, .line { border-color: #333336 !important; }
  .ink { color: #f3f3f3 !important; } .soft { color: #b9b9c0 !important; } .faint { color: #92929b !important; } .fill { background: #242426 !important; }
  .panel { background: #ffffff !important; } .digits, .press { color: #0a0a0b !important; } .panel .faint { color: #63636b !important; }
}";

pub struct Picture {
    pub id: &'static str,
    pub png: &'static [u8],
}
macro_rules! pictures {
    ($($id:literal),*) => { &[$(Picture { id: $id, png: include_bytes!(concat!("mail/", $id, ".png")) }),*] };
}
/// 96 x 96: the files of web/logos on a white tile. pintu.png is brand/pintu-icon.svg, 64 x 64.
static PICTURES: &[Picture] = pictures!["pintu", "postgres", "mysql", "mariadb", "mssql", "mongodb", "redis", "valkey", "ssh", "kubernetes", "logs", "s3", "r2", "b2", "spaces", "linode", "hetzner", "gcs", "minio", "silo", "tcp"];

fn picture(id: &str) -> Option<&'static Picture> {
    PICTURES.iter().find(|p| p.id == id)
}
pub fn kind_name(brand: &str) -> &str {
    match brand {
        "postgres" => "PostgreSQL",
        "mysql" => "MySQL",
        "mariadb" => "MariaDB",
        "mssql" => "SQL Server",
        "mongodb" => "MongoDB",
        "redis" => "Redis",
        "valkey" => "Valkey",
        "ssh" => "Linux server",
        "kubernetes" => "Kubernetes",
        "logs" => "Logs",
        "s3" => "Amazon S3",
        "r2" => "Cloudflare R2",
        "b2" => "Backblaze B2",
        "spaces" => "DigitalOcean Spaces",
        "linode" => "Linode Object Storage",
        "hetzner" => "Hetzner Object Storage",
        "gcs" => "Google Cloud Storage",
        "minio" => "MinIO",
        "silo" => "Silo",
        "tcp" => "Port",
        other => other,
    }
}

/// Names, reasons and notes come from people. None of it may turn into a link, a picture or a style.
fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\n', "<br>")
}
fn initials(name: &str) -> String {
    name.split_whitespace().filter_map(|w| w.chars().next()).take(2).flat_map(char::to_uppercase).collect()
}

/// For the programs that show no design, and for those who prefer it that way.
pub fn plain(m: &Message, link: &str) -> String {
    let mut out = m.text.clone();
    if !m.command.is_empty() {
        out += &format!("\n\nConnect with: {}", m.command);
    }
    if let Some(c) = &m.code {
        out += &format!("\n\nCode: {}\n{}\n\n{}\n{}", c.digits, c.valid, c.yes, c.no);
    }
    if m.button.is_empty() {
        out += &format!("\n\n{WHERE}: {link}\n");
    } else {
        out += &format!("\n\n{}:\n{link}\n", m.button);
    }
    if !m.after.is_empty() {
        out += &format!("\n{}\n", m.after);
    }
    out
}
pub const WHERE: &str = "If you can reach pintu from here";

/// The mail, and the pictures that it shows.
pub fn html(m: &Message, site: &str, link: &str) -> (String, Vec<&'static Picture>) {
    let mut pictures: Vec<_> = picture("pintu").into_iter().collect();
    let mut body = format!(r#"<h1 class="ink" style="margin:0;font:600 22px/1.35 {FONT};letter-spacing:-.2px;color:#18181b">{}</h1>"#, esc(&m.title));
    // The card says the same as the text, only better.
    match &m.about {
        Some(a) => {
            let pic = picture(&a.brand);
            pictures.extend(pic);
            body += &about(a, pic);
        }
        None => body += &paragraphs(&m.text),
    }
    if let Some(c) = &m.code {
        body += &code(c);
    }
    if !m.command.is_empty() {
        body += &format!(
            r#"<p class="soft" style="margin:22px 0 8px;font:14px/1.5 {FONT};color:#52525b">Connect with</p><table role="presentation" width="100%" cellpadding="0" cellspacing="0"><tr><td class="fill ink" style="padding:13px 16px;border-radius:10px;background:#f4f4f5;font:14px/1.5 {MONO};color:#18181b;word-break:break-word">{}</td></tr></table>"#,
            esc(&m.command)
        );
    }
    if !m.button.is_empty() {
        // The background is on the cell, or Outlook on Windows leaves it out.
        body += &format!(
            r#"<table role="presentation" cellpadding="0" cellspacing="0" style="margin:24px 0 0"><tr><td class="panel" style="border-radius:10px;background:#0a0a0b"><a class="press" href="{}" style="display:inline-block;padding:13px 22px;font:600 15px/1.3 {FONT};letter-spacing:0;color:#ffffff;text-decoration:none">{}</a></td></tr></table>"#,
            esc(link),
            esc(&m.button)
        );
    }
    if !m.after.is_empty() {
        body += &paragraphs(&m.after);
    }
    let last = if m.button.is_empty() { WHERE } else { "If the button doesn't work" };
    let page = format!(
        r#"<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><meta name="color-scheme" content="light dark"><meta name="supported-color-schemes" content="light dark"><meta name="format-detection" content="telephone=no,date=no,address=no,email=no,url=no"><title>{title}</title><style>{STYLE}</style></head>
<body class="page" style="margin:0;padding:0;background:#f4f4f5">
<div style="display:none;max-height:0;overflow:hidden;opacity:0">{preview}{gap}</div>
<table role="presentation" width="100%" cellpadding="0" cellspacing="0"><tr><td class="page" align="center" style="padding:36px 16px;background:#f4f4f5">
<table role="presentation" width="520" cellpadding="0" cellspacing="0" style="width:100%;max-width:520px;text-align:left">
<tr><td style="padding:0 4px 18px"><table role="presentation" cellpadding="0" cellspacing="0"><tr><td width="32"><img src="cid:pintu@pintu" width="32" height="32" alt="" style="display:block;border:0"></td><td class="ink" style="padding-left:11px;font:600 16px/1.3 {FONT};color:#18181b">{site}</td></tr></table></td></tr>
<tr><td class="card in" style="padding:30px 32px 32px;border:1px solid #e4e4e7;border-radius:16px;background:#ffffff">{body}</td></tr>
<tr><td class="faint" style="padding:18px 4px 0;font:13px/1.6 {FONT};color:#71717a;word-break:break-word">{last}: <a class="faint" href="{link}" style="color:#71717a">{link}</a></td></tr>
</table></td></tr></table></body></html>
"#,
        title = esc(&m.title),
        preview = esc(&preview(m)),
        // Or mail programs fill the line in the list with whatever comes next.
        gap = "&#8199;&#847; ".repeat(60),
        site = esc(site),
        link = esc(link),
    );
    (page, pictures)
}

/// The grey line next to the subject in the list. A locked phone shows it, so the code is not in it.
fn preview(m: &Message) -> String {
    match (&m.about, &m.code) {
        (Some(a), Some(_)) => a.facts.iter().take(3).map(|(k, v)| format!("{k}: {v}")).collect::<Vec<_>>().join(" · "),
        _ => m.text.lines().next().unwrap_or("").into(),
    }
}

fn paragraphs(text: &str) -> String {
    text.split("\n\n").filter(|p| !p.trim().is_empty()).map(|p| format!(r#"<p class="soft" style="margin:14px 0 0;font:15px/1.6 {FONT};color:#3f3f46;word-break:break-word">{}</p>"#, esc(p.trim()))).collect()
}

/// Who gets what, as a picture, and the rest in lines below. The <a> without an address keeps mail programs from making a
/// link of an email address.
fn about(a: &About, pic: Option<&Picture>) -> String {
    let side = |top: String, name: &str, below: &str| {
        format!(
            r#"<td width="44%" align="center" valign="top" style="padding:22px 6px 20px">{top}<div class="ink" style="margin-top:10px;font:600 15px/1.35 {FONT};color:#18181b;word-break:break-word">{}</div><div class="faint" style="font:13px/1.45 {FONT};color:#71717a;word-break:break-word"><a class="faint" style="color:#71717a;text-decoration:none">{}</a></div></td>"#,
            esc(name),
            // On a phone, an address may only break in front of its @.
            esc(below).replace('@', "&#8203;@")
        )
    };
    let logo = pic.map(|p| format!(r#"<img src="cid:{}@pintu" width="48" height="48" alt="" style="display:block;border:0">"#, p.id)).unwrap_or_default();
    let thing = side(logo, &a.resource, kind_name(&a.brand));
    let (id, name, email) = &a.who;
    let face = format!(
        r#"<table role="presentation" align="center" cellpadding="0" cellspacing="0"><tr><td width="48" height="48" align="center" valign="middle" style="border-radius:24px;background:{};font:600 17px/48px {FONT};color:#ffffff">{}</td></tr></table>"#,
        FACES[id.rem_euclid(8) as usize],
        esc(&initials(name))
    );
    let banner = format!(r#"{}<td class="faint" width="12%" align="center" valign="top" style="padding-top:33px;font:22px/26px {FONT};color:#71717a">&rarr;</td>{thing}"#, side(face, name, email));
    let rows: String = a
        .facts
        .iter()
        .map(|(k, v)| format!(r#"<tr><td class="faint line" width="92" valign="top" style="padding:10px 0 10px 18px;border-top:1px solid #e4e4e7;font:14px/1.5 {FONT};color:#71717a">{}</td><td class="ink line" valign="top" style="padding:10px 18px 10px 12px;border-top:1px solid #e4e4e7;font:14px/1.5 {FONT};color:#18181b;word-break:break-word">{}</td></tr>"#, esc(k), esc(v)))
        .collect();
    format!(
        r#"<table role="presentation" class="box" width="100%" cellpadding="0" cellspacing="0" style="margin:22px 0 0;border:1px solid #e4e4e7;border-radius:12px;border-collapse:separate"><tr><td><table role="presentation" width="100%" cellpadding="0" cellspacing="0"><tr>{banner}</tr></table><table role="presentation" width="100%" cellpadding="0" cellspacing="0">{rows}</table></td></tr></table>"#
    )
}

/// The code large and on its own, so it can be read out from a phone. Below it, what it does.
fn code(c: &Code) -> String {
    let way = |sign: &str, text: &str| {
        let (ask, rest) = text.split_once("? ").map(|(a, r)| (format!("{a}?"), r)).unwrap_or((text.into(), ""));
        format!(
            r#"<tr><td class="ink" width="28" valign="top" style="padding:9px 0;font:600 16px/1.5 {FONT};color:#18181b">{sign}</td><td class="soft" valign="top" style="padding:9px 0;font:15px/1.6 {FONT};color:#3f3f46"><b class="ink" style="font-weight:600;color:#18181b">{}</b> {}</td></tr>"#,
            esc(&ask),
            esc(rest)
        )
    };
    format!(
        r#"<table role="presentation" width="100%" cellpadding="0" cellspacing="0" style="margin:16px 0 14px"><tr><td class="panel" align="center" style="padding:22px 12px 20px;border-radius:12px;background:#0a0a0b"><div class="faint" style="font:13px/1.4 {FONT};color:#a1a1aa">{}</div><div class="digits" style="padding:8px 0;font:600 38px/1.2 {MONO};letter-spacing:3px;white-space:nowrap;color:#ffffff">{}</div><div class="faint" style="font:13px/1.4 {FONT};color:#a1a1aa">{}</div></td></tr></table><table role="presentation" width="100%" cellpadding="0" cellspacing="0">{}{}</table>"#,
        esc(&c.label),
        esc(&c.digits),
        esc(&c.valid),
        way("&#10003;", &c.yes),
        way("&#10005;", &c.no)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use pintu_core::proto::Kind;

    fn asked() -> Message {
        Message {
            title: "Budi asks for write on orders-db".into(),
            text: "Budi asks for write".into(),
            about: Some(About { who: (10, "Budi Santoso".into(), "budi@example.com".into()), resource: "orders-db".into(), brand: "postgres".into(), facts: vec![("Access", "write".into()), ("Reason", "<img src=x> & \"more\"".into())] }),
            code: Some(Code { label: "Your code".into(), digits: "4821 7730".into(), valid: "Works once".into(), yes: "Do you agree? Give it to Budi.".into(), no: "You don't? Keep it.".into() }),
            ..Default::default()
        }
    }

    #[test]
    fn what_people_type_stays_text() {
        let (page, _) = html(&asked(), "<b>Shop</b>", "https://pintu.example.com/requests/1");
        assert!(page.contains("&lt;img src=x&gt; &amp; &quot;more&quot;") && !page.contains("<img src=x>") && !page.contains("<b>Shop"));
    }

    #[test]
    fn nothing_is_loaded_from_outside() {
        let (page, pictures) = html(&asked(), "pintu", "https://pintu.example.com/requests/1");
        assert_eq!(page.matches("src=\"").count(), page.matches("src=\"cid:").count());
        assert!(pictures.iter().all(|p| page.contains(&format!("cid:{}@pintu", p.id))) && pictures.len() == 2);
        assert!(!page.contains("url("));
    }

    #[test]
    fn the_code_is_not_in_the_preview() {
        let m = asked();
        assert!(!preview(&m).contains("4821") && preview(&m).starts_with("Access: write"));
        assert!(html(&m, "pintu", "").0.contains(">4821 7730<") && plain(&m, "https://x").contains("Code: 4821 7730"));
    }

    #[test]
    fn every_kind_has_a_picture() {
        for k in Kind::ALL.iter().map(|k| k.as_str()).chain(Kind::BRANDS) {
            assert!(picture(k).is_some_and(|p| p.png.starts_with(b"\x89PNG")) && kind_name(k) != k, "{k}");
        }
    }
}
