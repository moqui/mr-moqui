/*
 * This software is in the public domain under CC0 1.0 Universal plus a
 * Grant of Patent License.
 *
 * To the extent possible under law, the author(s) have dedicated all
 * copyright and related and neighboring rights to this software to the
 * public domain worldwide. This software is distributed without any
 * warranty.
 *
 * You should have received a copy of the CC0 Public Domain Dedication
 * along with this software (see the LICENSE.md file). If not, see
 * <http://creativecommons.org/publicdomain/zero/1.0/>.
 */

//! `GET /bookFrame`: the document in which the pages of an e-book are shown (`m-book-reader`; docs/interfaces/Books.md,
//! "The frames"). It is on this site's origin and holds no data: its script, `js/WebrootBookFrame.js`, makes a frame for
//! each page of the book (`srcdoc`, `sandbox="allow-scripts"`, so an opaque origin), and such a frame has the policy of
//! the document that made it, which is this one's header.
//!
//! The policy names no host, unlike that of Assist's canvas (`llm/sandbox.rs`): in the Android and desktop apps the page
//! is on the app's own origin, whatever the request that reaches the server says. The scripts run by a nonce, new in
//! each answer, which nothing in a book can know or read. `frame-src 'none'` stops a frame from going anywhere, since a
//! browser holds a frame's navigations to the policy of the document around it, and `srcdoc` is no address.
//!
//! With `kind=pdf` it is the document for a PDF: its one frame reads the file with pdf.js, whose parser and renderer are
//! workers made of bytes (`blob:`), and whose decoders of scanned pages are WebAssembly. A worker made so has the policy too.

use std::collections::HashMap;

use axum::extract::Query;
use axum::response::Response;

use crate::http::plain;

/// The headers beside the policy: kept by nobody, as the nonce is of one answer; no referrer, no powerful feature.
const HEADERS: &[(&str, &str)] = &[
    ("content-type", "text/html; charset=utf-8"),
    ("cache-control", "no-store"),
    ("x-content-type-options", "nosniff"),
    ("referrer-policy", "no-referrer"),
    ("cross-origin-resource-policy", "same-origin"),
    (
        "permissions-policy",
        "camera=(), microphone=(), geolocation=(), payment=(), usb=(), serial=(), hid=(), display-capture=(), \
         clipboard-read=(), fullscreen=(), publickey-credentials-get=()",
    ),
];

/// The policy: the scripts of `nonce`, the styles that are written into the page, pictures and fonts made of bytes, and
/// nothing else, from here or anywhere; for a PDF workers made of bytes and WebAssembly too.
fn policy(nonce: &str, is_pdf: bool) -> String {
    let (wasm, workers) = if is_pdf {
        (" 'wasm-unsafe-eval'", "blob:")
    } else {
        ("", "'none'")
    };
    format!(
        "default-src 'none'; script-src 'nonce-{nonce}'{wasm}; style-src 'unsafe-inline'; img-src blob: data:; \
         font-src blob: data:; media-src 'none'; connect-src 'none'; object-src 'none'; frame-src 'none'; \
         child-src 'none'; worker-src {workers}; form-action 'none'; frame-ancestors 'self'; \
         base-uri 'none'"
    )
}

/// The document, whose scripts are asked for with `version`, so that a new release's are not taken from a cache.
fn html(nonce: &str, version: &str) -> String {
    let version: String = version
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_'))
        .take(40)
        .collect();
    let query = if version.is_empty() {
        String::new()
    } else {
        format!("?v={version}")
    };
    format!(
        "<!doctype html>\n<html><head><meta charset=\"utf-8\"><title>Book</title>\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
         <style>html,body{{margin:0;height:100%;overflow:hidden;background:transparent}}\
         iframe{{position:absolute;border:0;transform-origin:0 0}}</style></head><body>\
         <script nonce=\"{nonce}\" src=\"/js/WebrootBookFrame.js{query}\"></script></body></html>\n"
    )
}

/// `GET /bookFrame`, public: `v` is the version of the scripts, `kind=pdf` asks for the frame of a PDF, and nothing else is
/// read of the request.
pub(crate) async fn frame(Query(query): Query<HashMap<String, String>>) -> Response {
    let (Ok(first), Ok(second)) = (
        moqui_lib::private_fs::random_suffix(),
        moqui_lib::private_fs::random_suffix(),
    ) else {
        return plain(500, "the system gave no random bytes");
    };
    let nonce = first + &second;
    let version = query.get("v").map(String::as_str).unwrap_or_default();
    let is_pdf = query.get("kind").is_some_and(|kind| kind == "pdf");
    let mut builder = Response::builder()
        .status(200)
        .header("content-security-policy", policy(&nonce, is_pdf));
    for (name, value) in HEADERS {
        builder = builder.header(*name, *value);
    }
    builder
        .body(axum::body::Body::from(html(&nonce, version)))
        .unwrap_or_else(|_| plain(500, "the frame document header was not valid"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_policy_lets_only_the_readers_script_run_and_asks_for_nothing() {
        let answer = |version: &str| frame(Query(HashMap::from([("v".to_string(), version.to_string())])));
        let response = answer("1.2\"><script>").await;
        let header = |name: &str| response.headers()[name].to_str().unwrap().to_string();
        let csp = header("content-security-policy");
        let (_, rest) = csp.split_once("script-src 'nonce-").unwrap();
        let (nonce, _) = rest.split_once("';").unwrap();
        assert_eq!(nonce.len(), 32);
        for directive in [
            "default-src",
            "connect-src",
            "frame-src",
            "worker-src",
            "object-src",
            "form-action",
            "base-uri",
        ] {
            assert!(csp.contains(&format!("{directive} 'none'")), "{directive}: {csp}");
        }
        assert!(
            csp.contains("img-src blob: data:;") && csp.contains("frame-ancestors 'self'"),
            "{csp}"
        );
        // no host, so it holds on the apps' own origins too
        assert!(!csp.contains("//") && !csp.contains("unsafe-eval"), "{csp}");
        assert_eq!(header("cache-control"), "no-store");
        let body = axum::body::to_bytes(response.into_body(), 10_000).await.unwrap();
        let body = String::from_utf8(body.to_vec()).unwrap();
        assert!(
            body.contains(&format!(
                "<script nonce=\"{nonce}\" src=\"/js/WebrootBookFrame.js?v=1.2script\">"
            )),
            "{body}"
        );
        // each answer has a nonce of its own
        assert!(!header_of(&answer("").await).contains(nonce));
    }

    #[tokio::test]
    async fn the_policy_for_a_pdf_adds_workers_of_bytes_and_webassembly_and_nothing_else() {
        let policy_of = |kind: &str| {
            let query = HashMap::from([("kind".to_string(), kind.to_string())]);
            async { header_of(&frame(Query(query)).await) }
        };
        let without_nonce = |csp: String| {
            let (before, rest) = csp.split_once("'nonce-").unwrap();
            format!("{before}{}", rest.split_once('\'').unwrap().1)
        };
        let (pdf, epub) = (
            without_nonce(policy_of("pdf").await),
            without_nonce(policy_of("epub").await),
        );
        assert!(
            pdf.contains("connect-src 'none'") && !pdf.contains("'unsafe-eval'"),
            "{pdf}"
        );
        assert_eq!(
            pdf.replace(" 'wasm-unsafe-eval'", "")
                .replace("worker-src blob:", "worker-src 'none'"),
            epub
        );
    }

    fn header_of(response: &Response) -> String {
        response.headers()["content-security-policy"]
            .to_str()
            .unwrap()
            .to_string()
    }
}
