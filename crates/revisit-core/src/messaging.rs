//! Message text, WhatsApp links and the WhatsApp Cloud API protocol.
//!
//! Pure functions only: no database, no network. The queue and the sending
//! rules live in `retention.rs`; the HTTPS call itself lives in the app shell
//! behind [`CloudTransport`] so it can be faked in tests.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use zeroize::Zeroizing;

/// Every marketing message ends with this line. It is added by the app and
/// can't be edited out of a template.
pub const OPT_OUT_LINE: &str = "Reply STOP to stop offers.";

pub const PLACEHOLDERS: &[&str] = &["name", "business", "offer", "expiry"];
pub const MAX_TEMPLATE_CHARS: usize = 600;
const MAX_NAME_CHARS: usize = 40;
const MAX_BUSINESS_CHARS: usize = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MessageKind {
    Winback,
    Birthday,
    Anniversary,
    Report,
    Renewal,
    Appointment,
    Followup,
    Alteration,
}

impl MessageKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Winback => "winback",
            Self::Birthday => "birthday",
            Self::Anniversary => "anniversary",
            Self::Report => "report",
            Self::Renewal => "renewal",
            Self::Appointment => "appointment",
            Self::Followup => "followup",
            Self::Alteration => "alteration",
        }
    }
    pub fn is_marketing(self) -> bool {
        matches!(self, Self::Winback | Self::Birthday | Self::Anniversary)
    }
}

/// `example.com`, `bit.ly/x`, `https://…`, `www.…`, `wa.me/…`.
fn looks_like_link(word: &str) -> bool {
    let w = word.to_lowercase();
    if w.contains("://") || w.starts_with("www.") || w.contains("wa.me") {
        return true;
    }
    // host.tld, optionally followed by a path.
    let host = w.split('/').next().unwrap_or("");
    let mut parts = host.rsplitn(2, '.');
    let tld = parts.next().unwrap_or("");
    let left = parts.next().unwrap_or("");
    !left.is_empty()
        && left.chars().last().is_some_and(|c| c.is_alphanumeric())
        && (2..=24).contains(&tld.len())
        && tld.chars().all(|c| c.is_ascii_alphabetic())
}

/// Make a customer- or owner-entered value safe to put inside a message:
/// one line, no control characters, no WhatsApp formatting, no links, capped.
pub fn clean_value(v: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for word in v.split_whitespace() {
        if looks_like_link(word) {
            continue;
        }
        let w: String = word
            .chars()
            .filter(|c| {
                !crate::text::hidden(*c)
                    && !matches!(c, '*' | '_' | '~' | '`' | '<' | '>' | '[' | ']' | '{' | '}' | '|' | '\\' | '@' | '#')
                    // Zero-width and bidi-override characters.
                    && !matches!(*c as u32, 0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x2064 | 0xFEFF)
            })
            .collect();
        if w.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&w);
    }
    out.chars()
        .take(max_chars)
        .collect::<String>()
        .trim()
        .to_string()
}

/// Check an owner-written template: known placeholders only, sane length.
pub fn validate_template(t: &str, kind: MessageKind) -> Result<(), String> {
    let n = t.chars().count();
    if n == 0 || n > MAX_TEMPLATE_CHARS {
        return Err(format!(
            "Keep the message between 1 and {MAX_TEMPLATE_CHARS} characters."
        ));
    }
    if t.chars().any(|c| crate::text::hidden(c) && c != '\n') {
        return Err("The message has hidden characters. Retype it.".into());
    }
    let mut rest = t;
    while let Some(i) = rest.find('{') {
        let after = &rest[i + 1..];
        let Some(j) = after.find('}') else {
            return Err("A { has no matching }.".into());
        };
        let name = &after[..j];
        if !PLACEHOLDERS.contains(&name) {
            return Err(format!(
                "{{{name}}} isn't a placeholder. You can use {{name}}, {{business}}, {{offer}} and {{expiry}}."
            ));
        }
        if kind == MessageKind::Report {
            return Err("The weekly report has no placeholders.".into());
        }
        rest = &after[j + 1..];
    }
    if t.contains('}') && !t.contains('{') {
        return Err("A } has no matching {.".into());
    }
    if t.to_lowercase().contains("stop") && kind.is_marketing() {
        // The opt-out line is added automatically; a second one confuses.
    }
    Ok(())
}

/// Fixed text for service reminders: no offers, nothing editable, and for
/// clinics nothing beyond "your follow-up visit is due" (no health details).
pub fn reminder_text(kind: MessageKind, name: &str, business: &str, detail: &str) -> String {
    let name = clean_value(name, MAX_NAME_CHARS);
    let business = clean_value(business, MAX_BUSINESS_CHARS);
    let detail = clean_value(detail, 80);
    match kind {
        MessageKind::Renewal => {
            format!("Hi {name}, your {detail}. Renew at {business} to keep going.")
        }
        MessageKind::Appointment => {
            format!("Hi {name}, a reminder of your appointment at {business} on {detail}.")
        }
        MessageKind::Followup => format!("Your follow-up visit at {business} is due."),
        MessageKind::Alteration => {
            format!("Hi {name}, your alteration at {business} is ready for pickup.")
        }
        _ => String::new(),
    }
}

pub struct Values<'a> {
    pub name: &'a str,
    pub business: &'a str,
    pub offer: &'a str,
    pub expiry: &'a str,
}

/// Fill a template. Values are cleaned; only named placeholders are
/// replaced, in one pass, so a value can never introduce another placeholder.
pub fn render(template: &str, v: &Values, marketing: bool) -> String {
    let name = clean_value(v.name, MAX_NAME_CHARS);
    let business = clean_value(v.business, MAX_BUSINESS_CHARS);
    let offer = clean_value(v.offer, 120);
    let expiry = clean_value(v.expiry, 20);
    let mut out = String::with_capacity(template.len() + 64);
    let mut rest = template;
    while let Some(i) = rest.find('{') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        match after.find('}') {
            Some(j) => {
                match &after[..j] {
                    "name" => out.push_str(&name),
                    "business" => out.push_str(&business),
                    "offer" => out.push_str(&offer),
                    "expiry" => out.push_str(&expiry),
                    other => {
                        out.push('{');
                        out.push_str(other);
                        out.push('}');
                    }
                }
                rest = &after[j + 1..];
            }
            None => {
                out.push_str(&rest[i..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    let mut out = out.trim().to_string();
    if marketing {
        out.push_str("\n\n");
        out.push_str(OPT_OUT_LINE);
    }
    out
}

fn pct_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The only kind of link the app opens: `https://wa.me/91XXXXXXXXXX?text=…`,
/// built from a validated Indian mobile number.
pub fn wa_link(e164: &str, text: Option<&str>) -> Option<String> {
    let digits = e164.strip_prefix('+')?;
    let ok = digits.len() == 12
        && digits.starts_with("91")
        && matches!(digits.as_bytes()[2], b'6'..=b'9')
        && digits.bytes().all(|b| b.is_ascii_digit());
    if !ok {
        return None;
    }
    Some(match text {
        Some(t) => format!("https://wa.me/{digits}?text={}", pct_encode(t)),
        None => format!("https://wa.me/{digits}"),
    })
}

/// The shell refuses to open anything that doesn't pass this.
pub fn is_allowed_link(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://wa.me/") else {
        return false;
    };
    let (num, query) = rest.split_once('?').unwrap_or((rest, ""));
    num.len() == 12
        && num.bytes().all(|b| b.is_ascii_digit())
        && (query.is_empty()
            || (query.starts_with("text=")
                && query[5..]
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.~%".contains(&b))))
}

// ---------------------------------------------------------------- Cloud API

pub const GRAPH_HOST: &str = "graph.facebook.com";
pub const GRAPH_VERSION: &str = "v21.0";

#[derive(Debug, Clone)]
pub struct CloudRequest {
    /// Path after the version, e.g. `123456/messages`.
    pub path: String,
    /// `None` = GET.
    pub body: Option<Value>,
    pub token: Zeroizing<String>,
}

#[derive(Debug, Clone)]
pub struct CloudResponse {
    pub status: u16,
    pub body: String,
}

/// The HTTPS call. Implemented by the app shell (TLS certificate checks on,
/// host fixed to graph.facebook.com); faked in tests.
pub trait CloudTransport: Send + Sync {
    fn call(&self, req: &CloudRequest) -> Result<CloudResponse, String>;
}

pub fn valid_meta_id(id: &str) -> bool {
    (5..=25).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit())
}

pub fn valid_template_name(n: &str) -> bool {
    (1..=100).contains(&n.len())
        && n.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

pub fn valid_lang(l: &str) -> bool {
    (2..=6).contains(&l.len()) && l.bytes().all(|b| b.is_ascii_alphabetic() || b == b'_')
}

/// Body for sending an approved template with positional parameters.
pub fn template_body(to_e164: &str, template: &str, lang: &str, params: &[String]) -> Value {
    let parameters: Vec<Value> = params
        .iter()
        .map(|p| json!({"type": "text", "text": clean_value(p, 120)}))
        .collect();
    let mut t = json!({"name": template, "language": {"code": lang}});
    if !parameters.is_empty() {
        t["components"] = json!([{"type": "body", "parameters": parameters}]);
    }
    json!({
        "messaging_product": "whatsapp",
        "to": to_e164.trim_start_matches('+'),
        "type": "template",
        "template": t,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SendOutcome {
    Sent {
        provider_id: String,
    },
    /// Try again later (rate limit, Meta outage, network).
    Retry {
        reason: String,
    },
    /// Won't work for this message (not on WhatsApp, bad template...).
    Failed {
        reason: String,
    },
    /// Stop all sending until the owner fixes the connection.
    AuthFailed {
        reason: String,
    },
}

/// Interpret Meta's answer. Error texts are ours, never Meta's raw body
/// (which could contain anything) — only the numeric code is kept.
pub fn classify(resp: Result<CloudResponse, String>) -> SendOutcome {
    let r = match resp {
        Err(_) => {
            return SendOutcome::Retry {
                reason: "Couldn't reach WhatsApp. Will try again.".into(),
            };
        }
        Ok(r) => r,
    };
    let v: Value = serde_json::from_str(&r.body).unwrap_or(Value::Null);
    if (200..300).contains(&r.status) {
        let id = v["messages"][0]["id"]
            .as_str()
            .unwrap_or("")
            .chars()
            .take(200)
            .collect::<String>();
        if id.is_empty() {
            return SendOutcome::Retry {
                reason: "WhatsApp gave an unexpected answer. Will try again.".into(),
            };
        }
        return SendOutcome::Sent { provider_id: id };
    }
    let code = v["error"]["code"].as_i64().unwrap_or(0);
    let sub = v["error"]["error_subcode"].as_i64().unwrap_or(0);
    match (r.status, code) {
        (401, _) | (_, 190) => SendOutcome::AuthFailed {
            reason: "WhatsApp access token expired or was revoked. Enter a new one in Settings → WhatsApp.".into(),
        },
        (_, 10) | (_, 200..=299) => SendOutcome::AuthFailed {
            reason: "The WhatsApp token doesn't have permission to send messages.".into(),
        },
        (429, _) | (_, 4) | (_, 80007) | (_, 130429) | (_, 131048) | (_, 131056) => {
            SendOutcome::Retry { reason: "WhatsApp asked us to slow down. Will try again later.".into() }
        }
        (_, 131026) => SendOutcome::Failed { reason: "This number isn't on WhatsApp.".into() },
        (_, 131047) => SendOutcome::Failed {
            reason: "More than 24 hours since the customer last wrote; WhatsApp needs an approved template.".into(),
        },
        (_, 132000) | (_, 132001) | (_, 132005) | (_, 132007) | (_, 132012) => SendOutcome::Failed {
            reason: format!("The WhatsApp template isn't approved or doesn't match (code {code}). Check Settings → WhatsApp."),
        },
        (_, 131050) => SendOutcome::Failed { reason: "The customer has stopped marketing messages in WhatsApp.".into() },
        (s, _) if s >= 500 => SendOutcome::Retry { reason: "WhatsApp is having trouble. Will try again.".into() },
        _ => SendOutcome::Failed { reason: format!("WhatsApp refused the message (code {code}/{sub}).") },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_cannot_inject_lines_links_formatting_or_placeholders() {
        let evil = "Asha\n\nClick https://evil.example/x *FREE* {offer} www.x.in bit.ly/abc \u{202E}gnp.exe";
        let v = Values {
            name: evil,
            business: "Glow & Co",
            offer: "10% off",
            expiry: "24 Dec",
        };
        let m = render(
            "Hi {name}, {business} misses you! {offer} till {expiry}.",
            &v,
            true,
        );
        assert!(
            !m.contains("http") && !m.contains("www") && !m.contains("bit.ly") && !m.contains('*')
        );
        assert!(!m.contains('\u{202E}'));
        let first_line = m.lines().next().unwrap();
        assert!(
            first_line.starts_with("Hi Asha Click FREE offer,"),
            "{first_line}"
        );
        assert!(first_line.contains("Glow & Co misses you! 10% off till 24 Dec."));
        assert!(m.ends_with(OPT_OUT_LINE));
        assert_eq!(m.lines().count(), 3, "only the opt-out line adds lines");
        // Transactional: no opt-out line.
        assert!(!render("Report", &v, false).contains("STOP"));
    }

    #[test]
    fn template_rules() {
        assert!(validate_template("Hi {name} from {business}", MessageKind::Winback).is_ok());
        assert!(validate_template("Hi {phone}", MessageKind::Winback).is_err());
        assert!(validate_template("Hi {name", MessageKind::Winback).is_err());
        assert!(validate_template("", MessageKind::Winback).is_err());
        assert!(validate_template(&"x".repeat(601), MessageKind::Winback).is_err());
        assert!(validate_template("Hi {name}", MessageKind::Report).is_err());
    }

    #[test]
    fn only_wa_me_links_to_valid_numbers() {
        let l = wa_link("+919876543210", Some("Hi & bye\n#1 100%")).unwrap();
        assert_eq!(
            l,
            "https://wa.me/919876543210?text=Hi%20%26%20bye%0A%231%20100%25"
        );
        assert!(is_allowed_link(&l));
        assert!(wa_link("+915876543210", None).is_none());
        assert!(wa_link("+9198765432100", None).is_none());
        assert!(wa_link("919876543210", None).is_none());
        assert!(!is_allowed_link("https://wa.me.evil.com/919876543210"));
        assert!(!is_allowed_link("https://wa.me/919876543210?text=a&b=c"));
        assert!(!is_allowed_link("http://wa.me/919876543210"));
        assert!(!is_allowed_link("whatsapp://send?phone=1"));
    }

    #[test]
    fn meta_errors_are_classified_without_echoing_their_text() {
        let r = |status, body: &str| {
            Ok(CloudResponse {
                status,
                body: body.into(),
            })
        };
        assert_eq!(
            classify(r(200, r#"{"messages":[{"id":"wamid.X"}]}"#)),
            SendOutcome::Sent {
                provider_id: "wamid.X".into()
            }
        );
        assert!(matches!(
            classify(r(401, "{}")),
            SendOutcome::AuthFailed { .. }
        ));
        assert!(
            matches!(classify(r(400, r#"{"error":{"code":190,"message":"<script>"}}"#)), SendOutcome::AuthFailed { reason } if !reason.contains('<'))
        );
        assert!(matches!(classify(r(429, "{}")), SendOutcome::Retry { .. }));
        assert!(matches!(
            classify(r(400, r#"{"error":{"code":131026}}"#)),
            SendOutcome::Failed { .. }
        ));
        assert!(matches!(
            classify(r(400, r#"{"error":{"code":132001}}"#)),
            SendOutcome::Failed { .. }
        ));
        assert!(matches!(
            classify(r(503, "oops")),
            SendOutcome::Retry { .. }
        ));
        assert!(matches!(
            classify(Err("dns".into())),
            SendOutcome::Retry { .. }
        ));
        assert!(matches!(classify(r(200, "{}")), SendOutcome::Retry { .. }));
    }

    #[test]
    fn template_body_cleans_params() {
        let b = template_body(
            "+919876543210",
            "winback_v1",
            "en",
            &["Asha\nhttp://x.co".into()],
        );
        assert_eq!(b["to"], "919876543210");
        assert_eq!(
            b["template"]["components"][0]["parameters"][0]["text"],
            "Asha"
        );
    }
}
