//! Login web-view navigation policy and session-cookie harvest.
//!
//! Tauri's `on_navigation` reports main-frame and sub-frame navigations without
//! frame information, so the navigation decision allows the full union of the
//! production hosts and the reCAPTCHA subframe; `decide_page_load`, which is
//! main-frame only, then refuses any top-level commit that is not a
//! TrainingPeaks host. The cookie harvest is pure: it never reaches the network
//! and never prints the cookie value.

use std::fmt;

use url::Url;

use crate::error::CoreError;
use crate::secret::SecretString;

/// Cookie name the TrainingPeaks session uses (exact case required to accept).
pub const SESSION_COOKIE_NAME: &str = "Production_tpAuth";

/// A cookie value longer than this is refused rather than stored.
pub const MAX_COOKIE_VALUE_BYTES: usize = 4_096;

const TRAININGPEAKS_MAIN_HOSTS: [&str; 2] = ["home.trainingpeaks.com", "app.trainingpeaks.com"];
const TRAININGPEAKS_SUBFRAME_HOSTS: [&str; 1] = ["www.google.com"];

#[derive(Debug, Clone, PartialEq, Eq)]
enum PolicyKind {
    Production,
    Mock {
        scheme: String,
        host: String,
        port: u16,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NavigationPolicy {
    kind: PolicyKind,
}

impl NavigationPolicy {
    pub(crate) fn production() -> Self {
        Self {
            kind: PolicyKind::Production,
        }
    }

    pub(crate) fn mock(scheme: &str, host: &str, port: u16) -> Self {
        Self {
            kind: PolicyKind::Mock {
                scheme: scheme.to_ascii_lowercase(),
                host: host.to_ascii_lowercase(),
                port,
            },
        }
    }

    /// Any navigation (main frame or sub-frame): Tauri's `on_navigation` has no
    /// frame information, so this is the union of the allowed hosts.
    pub fn decide_navigation(&self, url: &Url) -> Result<(), LoginRefusal> {
        self.decide(url, true)
    }

    /// A main-frame page commit: narrower than `decide_navigation`.
    pub fn decide_page_load(&self, url: &Url) -> Result<(), LoginRefusal> {
        self.decide(url, false)
    }

    fn decide(&self, url: &Url, any_frame: bool) -> Result<(), LoginRefusal> {
        let scheme = url.scheme().to_ascii_lowercase();
        if scheme == "about" {
            // `about:` is opaque; compare the whole lowercased string so a
            // query, fragment or extra character cannot ride the allowlist.
            if any_frame && is_blank_about(url) {
                return Ok(());
            }
            return Err(refusal(url, RefusalReason::Scheme));
        }

        match &self.kind {
            PolicyKind::Production => {
                if scheme != "https" {
                    return Err(refusal(url, RefusalReason::Scheme));
                }
                if !url.username().is_empty() || url.password().is_some() {
                    return Err(refusal(url, RefusalReason::UserInfo));
                }
                let Some(host) = url.host_str().map(str::to_ascii_lowercase) else {
                    return Err(refusal(url, RefusalReason::Host));
                };
                let allowed = if any_frame {
                    TRAININGPEAKS_MAIN_HOSTS.contains(&host.as_str())
                        || TRAININGPEAKS_SUBFRAME_HOSTS.contains(&host.as_str())
                } else {
                    TRAININGPEAKS_MAIN_HOSTS.contains(&host.as_str())
                };
                if !allowed {
                    return Err(refusal(url, RefusalReason::Host));
                }
                if !matches!(url.port(), None | Some(443)) {
                    return Err(refusal(url, RefusalReason::Port));
                }
                Ok(())
            }
            PolicyKind::Mock {
                scheme: ms,
                host: mh,
                port: mp,
            } => {
                if scheme != *ms {
                    return Err(refusal(url, RefusalReason::Scheme));
                }
                if !url.username().is_empty() || url.password().is_some() {
                    return Err(refusal(url, RefusalReason::UserInfo));
                }
                let Some(host) = url.host_str().map(str::to_ascii_lowercase) else {
                    return Err(refusal(url, RefusalReason::Host));
                };
                if host != *mh {
                    return Err(refusal(url, RefusalReason::Host));
                }
                if url.port_or_known_default() != Some(*mp) {
                    return Err(refusal(url, RefusalReason::Port));
                }
                Ok(())
            }
        }
    }
}

fn is_blank_about(url: &Url) -> bool {
    let text = url.as_str().to_ascii_lowercase();
    text == "about:blank" || text == "about:srcdoc"
}

fn refusal(url: &Url, reason: RefusalReason) -> LoginRefusal {
    LoginRefusal {
        scheme: url.scheme().to_ascii_lowercase(),
        host: url.host_str().unwrap_or("").to_ascii_lowercase(),
        reason,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefusalReason {
    Scheme,
    Host,
    Port,
    UserInfo,
}

impl RefusalReason {
    pub fn as_str(self) -> &'static str {
        match self {
            RefusalReason::Scheme => "scheme",
            RefusalReason::Host => "host",
            RefusalReason::Port => "port",
            RefusalReason::UserInfo => "userinfo",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginRefusal {
    pub scheme: String,
    pub host: String,
    pub reason: RefusalReason,
}

impl LoginRefusal {
    pub fn into_error(self) -> CoreError {
        CoreError::LoginRefused {
            scheme: self.scheme,
            host: self.host,
            reason: self.reason.as_str().to_owned(),
        }
    }
}

impl fmt::Display for LoginRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}://{} refused: {}",
            self.scheme,
            self.host,
            self.reason.as_str()
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CookieCandidate {
    pub name: String,
    /// Zeroized on drop and redacted in `Debug`.
    pub value: SecretString,
    pub domain: Option<String>,
    pub http_only: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CookieRule {
    TrainingPeaks,
    Exact(String),
}

impl CookieRule {
    fn allows(&self, domain: &str) -> bool {
        let normalized = normalize_cookie_domain(domain);
        match self {
            CookieRule::TrainingPeaks => {
                normalized == "trainingpeaks.com" || normalized.ends_with(".trainingpeaks.com")
            }
            CookieRule::Exact(host) => {
                let host = host.to_ascii_lowercase();
                // WebKit reports the loopback IPv6 cookie domain as `::1`;
                // accept the bracketed spelling too.
                strip_brackets(&normalized) == strip_brackets(&host)
            }
        }
    }
}

pub(crate) fn normalize_cookie_domain(domain: &str) -> String {
    let lower = domain.to_ascii_lowercase();
    lower.trim_start_matches('.').to_owned()
}

fn strip_brackets(host: &str) -> &str {
    host.strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .unwrap_or(host)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CookieRejection {
    /// The name differs from `Production_tpAuth` in case only.
    WrongNameCase,
    Domain,
    EmptyValue,
    TooLong,
    NotCookieOctets,
    PrefixedValue,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Harvest {
    Found(SecretString),
    None,
    Rejected(CookieRejection),
}

/// Harvests the session cookie from the cookies a login window reports.
///
/// A cookie whose name matches `Production_tpAuth` case-insensitively is a
/// candidate. A non-HttpOnly candidate is a script-set decoy and is ignored;
/// the first candidate that passes every rule wins. Other failed candidates
/// contribute the first rejection, which is returned when nothing is found.
pub fn harvest(cookies: &[CookieCandidate], rule: &CookieRule) -> Harvest {
    let mut first_rejection: Option<CookieRejection> = None;
    for cookie in cookies {
        if !cookie.name.eq_ignore_ascii_case(SESSION_COOKIE_NAME) {
            continue;
        }
        if !cookie.http_only {
            // Script-set decoy: ignore and keep looking.
            continue;
        }
        match validate(cookie, rule) {
            Ok(secret) => return Harvest::Found(secret),
            Err(reason) => {
                if first_rejection.is_none() {
                    first_rejection = Some(reason);
                }
            }
        }
    }
    match first_rejection {
        Some(reason) => Harvest::Rejected(reason),
        None => Harvest::None,
    }
}

fn validate(cookie: &CookieCandidate, rule: &CookieRule) -> Result<SecretString, CookieRejection> {
    if cookie.name != SESSION_COOKIE_NAME {
        return Err(CookieRejection::WrongNameCase);
    }
    let Some(domain) = cookie.domain.as_deref() else {
        return Err(CookieRejection::Domain);
    };
    if !rule.allows(domain) {
        return Err(CookieRejection::Domain);
    }
    if let Some(reason) = value_rejection(cookie.value.expose()) {
        return Err(reason);
    }
    Ok(cookie.value.clone())
}

fn value_rejection(value: &str) -> Option<CookieRejection> {
    if value.is_empty() {
        return Some(CookieRejection::EmptyValue);
    }
    if value.len() > MAX_COOKIE_VALUE_BYTES {
        return Some(CookieRejection::TooLong);
    }
    if value.starts_with(&format!("{SESSION_COOKIE_NAME}=")) {
        return Some(CookieRejection::PrefixedValue);
    }
    if !value.bytes().all(is_cookie_octet) {
        return Some(CookieRejection::NotCookieOctets);
    }
    None
}

/// RFC 6265 cookie-octet: `%x21 / %x23-2B / %x2D-3A / %x3C-5B / %x5D-7E`.
fn is_cookie_octet(byte: u8) -> bool {
    matches!(byte, 0x21 | 0x23..=0x2B | 0x2D..=0x3A | 0x3C..=0x5B | 0x5D..=0x7E)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy_production() -> NavigationPolicy {
        NavigationPolicy::production()
    }

    fn policy_mock() -> NavigationPolicy {
        NavigationPolicy::mock("http", "127.0.0.1", 8080)
    }

    fn url(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    #[test]
    fn production_navigation_allows_tp_hosts_and_recaptcha() {
        let p = policy_production();
        for s in [
            "https://home.trainingpeaks.com/login",
            "https://home.trainingpeaks.com:443/login",
            "https://app.trainingpeaks.com/calendar",
            "https://www.google.com/recaptcha/api.js",
            "about:blank",
            "about:srcdoc",
        ] {
            assert!(p.decide_navigation(&url(s)).is_ok(), "{s}");
        }
    }

    #[test]
    fn production_page_load_refuses_recaptcha_and_about() {
        let p = policy_production();
        for s in [
            "https://home.trainingpeaks.com/login",
            "https://app.trainingpeaks.com/",
        ] {
            assert!(p.decide_page_load(&url(s)).is_ok(), "{s}");
        }
        assert_eq!(
            p.decide_page_load(&url("https://www.google.com/"))
                .unwrap_err()
                .reason,
            RefusalReason::Host
        );
        assert_eq!(
            p.decide_page_load(&url("about:blank")).unwrap_err().reason,
            RefusalReason::Scheme
        );
    }

    #[test]
    fn production_refuses_lookalikes_userinfo_ports_http_and_other_about() {
        let p = policy_production();
        assert_eq!(
            p.decide_navigation(&url("https://eviltrainingpeaks.com/"))
                .unwrap_err()
                .reason,
            RefusalReason::Host
        );
        assert_eq!(
            p.decide_navigation(&url("https://home.trainingpeaks.com.evil.com/"))
                .unwrap_err()
                .reason,
            RefusalReason::Host
        );
        assert_eq!(
            p.decide_navigation(&url("https://user:pass@home.trainingpeaks.com/"))
                .unwrap_err()
                .reason,
            RefusalReason::UserInfo
        );
        assert_eq!(
            p.decide_navigation(&url("https://home.trainingpeaks.com:8443/"))
                .unwrap_err()
                .reason,
            RefusalReason::Port
        );
        assert_eq!(
            p.decide_navigation(&url("http://home.trainingpeaks.com/"))
                .unwrap_err()
                .reason,
            RefusalReason::Scheme
        );
        for s in [
            "about:blank?x=1",
            "about:srcdoc#frag",
            "about:blank2",
            "about:version",
        ] {
            assert_eq!(
                p.decide_navigation(&url(s)).unwrap_err().reason,
                RefusalReason::Scheme,
                "{s}"
            );
        }
    }

    #[test]
    fn mock_allows_exact_origin_and_refuses_everything_else() {
        let p = policy_mock();
        assert!(
            p.decide_navigation(&url("http://127.0.0.1:8080/login"))
                .is_ok()
        );
        assert!(
            p.decide_page_load(&url("http://127.0.0.1:8080/login"))
                .is_ok()
        );
        assert!(p.decide_navigation(&url("about:blank")).is_ok());
        assert!(p.decide_navigation(&url("about:srcdoc")).is_ok());
        assert_eq!(
            p.decide_navigation(&url("http://127.0.0.1:8081/login"))
                .unwrap_err()
                .reason,
            RefusalReason::Port
        );
        assert_eq!(
            p.decide_navigation(&url("http://localhost:8080/login"))
                .unwrap_err()
                .reason,
            RefusalReason::Host
        );
        assert_eq!(
            p.decide_navigation(&url("https://127.0.0.1:8080/login"))
                .unwrap_err()
                .reason,
            RefusalReason::Scheme
        );
        assert_eq!(
            p.decide_navigation(&url("https://home.trainingpeaks.com/"))
                .unwrap_err()
                .reason,
            RefusalReason::Scheme
        );
        assert_eq!(
            p.decide_page_load(&url("about:blank")).unwrap_err().reason,
            RefusalReason::Scheme
        );
        assert_eq!(
            p.decide_navigation(&url("http://user@127.0.0.1:8080/login"))
                .unwrap_err()
                .reason,
            RefusalReason::UserInfo
        );
    }

    #[test]
    fn refusal_into_error_carries_only_scheme_host_reason() {
        let p = policy_production();
        let refusal = p
            .decide_navigation(&url("http://evil.example/secret?x=1"))
            .unwrap_err();
        assert_eq!(refusal.scheme, "http");
        assert_eq!(refusal.host, "evil.example");
        let err = refusal.into_error();
        match err {
            CoreError::LoginRefused {
                scheme,
                host,
                reason,
            } => {
                assert_eq!(scheme, "http");
                assert_eq!(host, "evil.example");
                assert_eq!(reason, "scheme");
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    fn cand(name: &str, value: &str, domain: Option<&str>, http_only: bool) -> CookieCandidate {
        CookieCandidate {
            name: name.to_owned(),
            value: SecretString::new(value),
            domain: domain.map(str::to_owned),
            http_only,
        }
    }

    fn tp_rule() -> CookieRule {
        CookieRule::TrainingPeaks
    }

    #[test]
    fn harvest_ignores_http_only_decoy_and_finds_later_valid_cookie() {
        let cookies = [
            cand(
                "Production_tpAuth",
                "decoy",
                Some(".trainingpeaks.com"),
                false,
            ),
            cand(
                "Production_tpAuth",
                "valid-value",
                Some(".trainingpeaks.com"),
                true,
            ),
        ];
        match harvest(&cookies, &tp_rule()) {
            Harvest::Found(secret) => assert_eq!(secret.expose(), "valid-value"),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn harvest_decoy_alone_is_none() {
        let cookies = [cand(
            "Production_tpAuth",
            "decoy",
            Some(".trainingpeaks.com"),
            false,
        )];
        assert_eq!(harvest(&cookies, &tp_rule()), Harvest::None);
    }

    #[test]
    fn harvest_accepts_apex_and_subdomains_but_not_lookalikes() {
        for domain in [
            "trainingpeaks.com",
            ".trainingpeaks.com",
            "app.trainingpeaks.com",
            "..APP.TrainingPeaks.com",
        ] {
            let cookies = [cand("Production_tpAuth", "v", Some(domain), true)];
            assert!(
                matches!(harvest(&cookies, &tp_rule()), Harvest::Found(_)),
                "{domain}"
            );
        }
        for domain in [
            "eviltrainingpeaks.com",
            ".trainingpeaks.com.evil.com",
            "trainingpeaks.co",
            "",
        ] {
            let cookies = [cand("Production_tpAuth", "v", Some(domain), true)];
            assert_eq!(
                harvest(&cookies, &tp_rule()),
                Harvest::Rejected(CookieRejection::Domain),
                "{domain}"
            );
        }
    }

    #[test]
    fn harvest_missing_domain_is_rejected_domain() {
        let cookies = [cand("Production_tpAuth", "v", None, true)];
        assert_eq!(
            harvest(&cookies, &tp_rule()),
            Harvest::Rejected(CookieRejection::Domain)
        );
    }

    #[test]
    fn harvest_rejects_wrong_name_case() {
        let cookies = [cand(
            "production_tpauth",
            "v",
            Some(".trainingpeaks.com"),
            true,
        )];
        assert_eq!(
            harvest(&cookies, &tp_rule()),
            Harvest::Rejected(CookieRejection::WrongNameCase)
        );
    }

    #[test]
    fn harvest_rejects_bad_values() {
        let cases = [
            ("", CookieRejection::EmptyValue),
            ("Production_tpAuth=abc", CookieRejection::PrefixedValue),
            ("abc;def", CookieRejection::NotCookieOctets),
            ("abc def", CookieRejection::NotCookieOctets),
            ("abc\nd", CookieRejection::NotCookieOctets),
            ("café", CookieRejection::NotCookieOctets),
        ];
        for (value, expected) in cases {
            let cookies = [cand(
                "Production_tpAuth",
                value,
                Some(".trainingpeaks.com"),
                true,
            )];
            assert_eq!(
                harvest(&cookies, &tp_rule()),
                Harvest::Rejected(expected),
                "{value:?}"
            );
        }
        let long = "a".repeat(MAX_COOKIE_VALUE_BYTES + 1);
        let cookies = [cand(
            "Production_tpAuth",
            &long,
            Some(".trainingpeaks.com"),
            true,
        )];
        assert_eq!(
            harvest(&cookies, &tp_rule()),
            Harvest::Rejected(CookieRejection::TooLong)
        );
        let max = "a".repeat(MAX_COOKIE_VALUE_BYTES);
        let cookies = [cand(
            "Production_tpAuth",
            &max,
            Some(".trainingpeaks.com"),
            true,
        )];
        assert!(matches!(harvest(&cookies, &tp_rule()), Harvest::Found(_)));
    }

    #[test]
    fn harvest_returns_first_rejection_when_none_found() {
        let cookies = [
            cand("Production_tpAuth", "v", Some("evil.com"), true),
            cand("Production_tpAuth", "", Some(".trainingpeaks.com"), true),
        ];
        assert_eq!(
            harvest(&cookies, &tp_rule()),
            Harvest::Rejected(CookieRejection::Domain)
        );
    }

    #[test]
    fn harvest_mock_exact_host_including_ipv6_brackets() {
        let rule = CookieRule::Exact("127.0.0.1".to_owned());
        let ok = [cand("Production_tpAuth", "v", Some("127.0.0.1"), true)];
        assert!(matches!(harvest(&ok, &rule), Harvest::Found(_)));
        let other = [cand("Production_tpAuth", "v", Some("localhost"), true)];
        assert_eq!(
            harvest(&other, &rule),
            Harvest::Rejected(CookieRejection::Domain)
        );

        let v6 = CookieRule::Exact("::1".to_owned());
        for domain in ["::1", "[::1]"] {
            let cookies = [cand("Production_tpAuth", "v", Some(domain), true)];
            assert!(
                matches!(harvest(&cookies, &v6), Harvest::Found(_)),
                "{domain}"
            );
        }
    }
}
