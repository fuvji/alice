//! Privacy policy primitives: URL de-tracking, header shaping, partition keys.
//!
//! These are pure functions so they can be unit-tested and benchmarked without
//! a browser. The shell applies them to every request it emits.

use crate::url::Url;

/// Query parameters that only exist to identify a person or a click.
const TRACKING_PARAMS: &[&str] = &[
    "fbclid",
    "gclid",
    "dclid",
    "gbraid",
    "wbraid",
    "msclkid",
    "yclid",
    "twclid",
    "ttclid",
    "igshid",
    "mc_cid",
    "mc_eid",
    "_hsenc",
    "_hsmi",
    "mkt_tok",
    "vero_id",
    "vero_conv",
    "oly_anon_id",
    "oly_enc_id",
    "rb_clickid",
    "s_cid",
    "wickedid",
    "sc_cid",
    "_ga",
    "_gl",
    "pk_campaign",
    "pk_kwd",
    "pk_source",
    "pk_medium",
    "hsa_acc",
    "hsa_cam",
    "hsa_grp",
    "hsa_ad",
    "hsa_src",
    "hsa_tgt",
    "hsa_kw",
    "hsa_mt",
    "hsa_net",
    "ref_src",
    "ref_url",
    "campaignid",
    "adgroupid",
    "adid",
    "campid",
    "elqtrackid",
    "elqtrack",
    "trkcampaign",
    "srsltid",
    "_openstat",
    "epik",
    "rdt_cid",
    "mibextid",
    "_branch_match_id",
    "_branch_referrer",
    "irclickid",
    "irgwc",
    "si",
    "spm",
    "scm",
    "share_id",
    "trk",
    "trkc",
    "_bta_tid",
    "_bta_c",
    "dm_i",
    "ef_id",
    "s_kwcid",
    "_kx",
    "ml_subscriber",
    "ml_subscriber_hash",
    "pk_cid",
    "pk_content",
    "pk_group",
    "pk_placement",
    "mtm_campaign",
    "mtm_source",
    "mtm_medium",
    "mtm_keyword",
    "mtm_content",
    "mtm_cid",
    "mtm_group",
    "mtm_placement",
    "gad_source",
    "gclsrc",
    "srsltid",
    "li_fat_id",
    "igsh",
    "fb_action_ids",
    "fb_action_types",
    "fb_source",
    "fb_ref",
    "ga_source",
    "ga_medium",
    "ga_campaign",
    "ga_term",
    "ga_content",
    "wt_mc",
    "wt_zmc",
];

/// Headers Alice always asserts.
pub const HEADER_SET: &[(&str, &str)] = &[("dnt", "1"), ("sec-gpc", "1")];

/// Headers stripped from every request; `referer` sits first so the cross-site
/// plan can reuse the same list. Every `Sec-CH-*` hint narrows the device
/// fingerprint, and `x-client-data` is Chromium's experiment payload.
pub const HEADER_REMOVE_ALL: &[&str] = &[
    "referer",
    "x-client-data",
    "sec-ch-ua",
    "sec-ch-ua-mobile",
    "sec-ch-ua-platform",
    "sec-ch-ua-arch",
    "sec-ch-ua-model",
    "sec-ch-ua-bitness",
    "sec-ch-ua-full-version",
    "sec-ch-ua-full-version-list",
    "sec-ch-ua-platform-version",
    "sec-ch-ua-wow64",
    "sec-ch-ua-form-factors",
    "sec-ch-prefers-color-scheme",
    "sec-ch-prefers-reduced-motion",
    "sec-ch-prefers-contrast",
    "sec-ch-viewport-width",
    "sec-ch-viewport-height",
    "sec-ch-device-memory",
    "sec-ch-dpr",
];

/// Headers the shell must not send, and the ones it always sends.
///
/// Both lists are static, so building a plan is two pointer writes and no
/// allocation. That matters: the plan is built for every request.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HeaderPlan {
    pub set: &'static [(&'static str, &'static str)],
    pub remove: &'static [&'static str],
}

/// Build the header plan for a request.
///
/// Cross-site requests lose the referrer and every user-agent client hint that
/// would narrow the fingerprint. `DNT` and `Sec-GPC` are always asserted: they
/// are a request, not a promise, and Alice enforces the policy itself anyway.
#[inline]
pub fn header_plan(cross_site: bool) -> HeaderPlan {
    HeaderPlan {
        set: HEADER_SET,
        // Same-site requests keep the referrer; cross-site requests take the
        // whole list. One list keeps the two plans from drifting apart.
        remove: if cross_site {
            HEADER_REMOVE_ALL
        } else {
            &HEADER_REMOVE_ALL[1..]
        },
    }
}

/// True when the query contains at least one tracking parameter.
///
/// The session calls this before touching the URL so a clean request never
/// pays for a copy.
pub fn has_tracking(url: &Url) -> bool {
    let Some(query) = url.query() else {
        return false;
    };
    query.split('&').any(|pair| {
        let name = pair.split('=').next().unwrap_or(pair);
        !name.is_empty() && is_tracking_param(name)
    })
}

/// Remove tracking parameters in place and report how many were dropped.
///
/// The clean path exits after the detection scan and allocates nothing. The
/// dirty path edits the target buffer in place, so it allocates nothing either
/// once a shared URL has copied its buffer on write.
pub fn strip_tracking(url: &mut Url) -> usize {
    if !has_tracking(url) {
        return 0;
    }
    url.retain_query(|pair| {
        let name = pair.split('=').next().unwrap_or(pair);
        !is_tracking_param(name)
    })
}

fn is_tracking_param(name: &str) -> bool {
    // Compare bytes: query names can hold non-ASCII text, and slicing a str at
    // byte 4 would panic when that offset falls inside a multi-byte character.
    if name.len() >= 4 && name.as_bytes()[..4].eq_ignore_ascii_case(b"utm_") {
        return true;
    }
    if name.len() >= 5 && name.as_bytes()[..5].eq_ignore_ascii_case(b"_gac_") {
        return true;
    }
    TRACKING_PARAMS
        .iter()
        .any(|candidate| name.eq_ignore_ascii_case(candidate))
}

/// The registrable site a host belongs to, approximated without a PSL download.
/// A short list of common two-label public suffixes covers the realistic cases;
/// everything else falls back to the last two labels.
pub fn site_key(host: &str) -> &str {
    const TWO_LABEL: &[&str] = &[
        "co.uk", "org.uk", "ac.uk", "gov.uk", "me.uk", "com.au", "net.au", "org.au", "co.jp",
        "co.nz", "co.in", "com.br", "com.tr", "com.cn", "com.mx", "co.za", "com.sg", "co.kr",
        "com.ar", "com.pl", "co.il",
    ];

    let host = host.strip_prefix("www.").unwrap_or(host);
    let Some(last_dot) = host.rfind('.') else {
        return host;
    };
    let tld = &host[last_dot + 1..];

    if let Some(prev_dot) = host[..last_dot].rfind('.') {
        let candidate = &host[prev_dot + 1..];
        if TWO_LABEL.contains(&candidate) {
            if let Some(third_dot) = host[..prev_dot].rfind('.') {
                return &host[third_dot + 1..];
            }
            return host;
        }
        let _ = tld;
        return &host[prev_dot + 1..];
    }
    host
}

/// True when two hosts are different sites.
pub fn is_third_party(a: &str, b: &str) -> bool {
    !a.is_empty() && !b.is_empty() && site_key(a) != site_key(b)
}

/// Storage partition key for a frame inside a top-level site.
pub fn partition(top_level: &str, frame: &str) -> String {
    let mut key = String::with_capacity(top_level.len() + frame.len() + 1);
    key.push_str(site_key(top_level));
    key.push('|');
    key.push_str(site_key(frame));
    key
}

/// Referrer to send when navigating from `source` to `target`.
///
/// Same-site requests get the bare origin. Cross-site requests get nothing.
pub fn referrer_for(source: &Url, target: &Url) -> Option<String> {
    if is_third_party(&source.host, &target.host) {
        None
    } else {
        Some(source.origin())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_known_trackers() {
        let mut url = Url::parse(
            "https://shop.test/p?utm_source=news&id=7&fbclid=abc&gclid=x&utm_medium=email&q=red",
        )
        .unwrap();
        assert_eq!(strip_tracking(&mut url), 4);
        assert_eq!(url.query(), Some("id=7&q=red"));
        assert_eq!(url.request_target(), "/p?id=7&q=red");
        assert_eq!(
            url.to_string(),
            "https://shop.test/p?id=7&q=red"
        );
    }

    #[test]
    fn detects_tracking_before_copying() {
        let dirty = Url::parse("https://a.test/?utm_source=x&id=1").unwrap();
        let clean = Url::parse("https://a.test/?id=1&sort=new").unwrap();
        assert!(has_tracking(&dirty));
        assert!(!has_tracking(&clean));
        assert!(!has_tracking(&Url::parse("https://a.test/").unwrap()));
    }

    #[test]
    fn leaves_clean_query_untouched() {
        let mut url = Url::parse("https://a.test/?page=2&sort=new").unwrap();
        assert_eq!(strip_tracking(&mut url), 0);
        assert_eq!(url.query(), Some("page=2&sort=new"));
    }

    #[test]
    fn removes_all_params_when_all_track() {
        let mut url = Url::parse("https://a.test/?utm_source=x&fbclid=y").unwrap();
        assert_eq!(strip_tracking(&mut url), 2);
        assert_eq!(url.query(), None);
        assert_eq!(url.request_target(), "/");
        assert_eq!(url.to_string(), "https://a.test/");
    }

    #[test]
    fn site_key_handles_compound_suffixes() {
        assert_eq!(site_key("news.bbc.co.uk"), "bbc.co.uk");
        assert_eq!(site_key("a.b.example.com"), "example.com");
        assert_eq!(site_key("www.github.com"), "github.com");
        assert_eq!(site_key("localhost"), "localhost");
    }

    #[test]
    fn third_party_uses_site_key() {
        assert!(!is_third_party("www.example.com", "cdn.example.com"));
        assert!(is_third_party("example.com", "tracker.test"));
    }

    #[test]
    fn referrer_is_withheld_cross_site() {
        let a = Url::parse("https://news.example.com/a").unwrap();
        let b = Url::parse("https://other.test/x").unwrap();
        assert_eq!(referrer_for(&a, &b), None);
        let c = Url::parse("https://cdn.example.com/b").unwrap();
        assert_eq!(
            referrer_for(&a, &c).as_deref(),
            Some("https://news.example.com")
        );
    }

    #[test]
    fn header_plan_freezes_client_hints() {
        let plan = header_plan(true);
        assert!(plan.remove.contains(&"referer"));
        assert!(plan.remove.contains(&"sec-ch-ua-platform"));
        assert!(plan.remove.contains(&"sec-ch-prefers-color-scheme"));
        assert!(plan.set.contains(&("dnt", "1")));
        assert!(plan.set.contains(&("sec-gpc", "1")));
        assert!(!header_plan(false).remove.contains(&"referer"));
    }

    #[test]
    fn cross_site_plan_removes_every_same_site_header_plus_referer() {
        let cross = header_plan(true);
        let same = header_plan(false);
        for name in same.remove {
            assert!(cross.remove.contains(name), "cross-site plan dropped {name}");
        }
        assert_eq!(cross.remove.len(), same.remove.len() + 1);
    }

    #[test]
    fn strips_newer_click_and_share_identifiers() {
        let mut url = Url::parse(
            "https://shop.test/p?srsltid=abc&rdt_cid=1&mibextid=2&epik=3&id=4&_openstat=x",
        )
        .unwrap();
        assert_eq!(strip_tracking(&mut url), 5);
        assert_eq!(url.query(), Some("id=4"));
        let mut social = Url::parse(
            "https://shop.test/p?li_fat_id=a&igsh=b&fb_action_ids=c&ga_source=d&wt_mc=e&_gac_123=f&id=9",
        )
        .unwrap();
        assert_eq!(strip_tracking(&mut social), 6);
        assert_eq!(social.query(), Some("id=9"));
        let mut normal = Url::parse("https://shop.test/p?gallery=1&igshid_extra=2").unwrap();
        assert_eq!(strip_tracking(&mut normal), 0);
    }

    #[test]
    fn non_ascii_query_names_do_not_panic() {
        for raw in [
            "https://shop.test/p?a\u{00e9}\u{00e9}=1&id=2",
            "https://shop.test/p?\u{00e9}\u{00e9}\u{00e9}=1&utm_source=mail",
            "https://shop.test/p?\u{4e2d}\u{6587}=1&fbclid=x",
        ] {
            let mut url = Url::parse(raw).unwrap();
            let had_tracking = has_tracking(&url);
            let removed = strip_tracking(&mut url);
            assert_eq!(removed > 0, had_tracking, "{raw}");
        }
    }

    #[test]
    fn partition_is_double_keyed() {
        assert_eq!(
            partition("news.example.com", "ads.other.test"),
            "example.com|other.test"
        );
    }
}
