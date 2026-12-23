# V14 Data Protection

The framework's status for each OWASP ASVS 5.0.0 requirement of chapter V14 at levels 1 to 3. The topic is in our words;
the requirement's own text is in [ASVS 5.0.0](https://github.com/OWASP/ASVS/tree/v5.0.0/5.0/en). How to read this
table, and what a status claims, is in the [index](README.md).

## V14.1 Data Protection Documentation

| Requirement | L | Topic | Status | Evidence | Proof |
| --- | --- | --- | --- | --- | --- |
| v5.0.0-14.1.1 | 2 | Sensitive data inventoried and given protection levels | Application | field `encrypt="true"`, `entity/sensitive.rs` lists, conf secrets (`conf_schema::attribute_secret`), `context/identity.rs` secret names; own secrets in Attack-Surface-Data Assets (map) | - |
| v5.0.0-14.1.2 | 2 | Each protection level has written handling rules | Application | none; Attack-Surface-Data "Threat model: stored secrets" (map) | - |

## V14.2 General Data Protection

| Requirement | L | Topic | Status | Evidence | Proof |
| --- | --- | --- | --- | --- | --- |
| v5.0.0-14.2.1 | 1 | Secrets never in URLs or query strings | Gap | seen: SEC-FIL-64; `authUsername` and `authPassword` are read from the body only (`screen/mod.rs` `authenticate`), and `api_key` in the query is refused | - |
| v5.0.0-14.2.2 | 2 | Server-side caches keep no sensitive data | Gap | likely: the entity cache keeps decrypted encrypted fields with no expiry (Attack-Surface-Data "Where a decrypted value goes" (map); `entity/cache.rs` excludes none); proxies held off by `screen-render` `Cache-Control` | - |
| v5.0.0-14.2.3 | 2 | No sensitive data to third-party trackers | Framework | no third-party script in the shell; RUM posts to the server's own `/rum/*` with inputs and text masked (`WebrootRum.js`); mail remote images hidden, `no-referrer` (map) | V14DataProtection "v5.0.0-14.2.3: the sign-in page loads nothing from another site"; V14DataProtection "v5.0.0-14.2.3: the signed-in shell and app pages load nothing from another site" |
| v5.0.0-14.2.4 | 2 | Data protection controls implemented as documented | Gap | `known_gap_a_changed_ciphertext_is_not_detected`, `known_gap_the_key_is_aes_128_from_10_pbkdf2_iterations_and_a_fixed_salt` (`crypto_tests.rs`); `ServiceJobRun.parameters` kept unencrypted (map) | - |
| v5.0.0-14.2.5 | 3 | Caches hold only what they should, and a missing file is not another page | Gap | met: a screen's answer is `no-store`, only static files are public, and an unknown path is a 404; not met: `/qapps` takes extra path, so for a signed-in user a missing file such as `/qapps/none.css` answers the shell page with 200 (likely; not run), though `no-store` | V14DataProtection "v5.0.0-14.3.2: a screen's answer is Cache-Control no-store and never public"; `an_unknown_path_is_404_over_http_and_a_not_found_error_from_make_render`; to write: black-box |
| v5.0.0-14.2.6 | 3 | Least sensitive data answered, masked until asked for | Application | the tools: `encrypt="true"` and password fields are left out of generic reads, which say only that a value is set; grids show `********` (`crates/moqui-tools/src/grid.rs` `hidden_value`), and automatic forms, documents and AI tools leave them out (docs/security/Attack-Surface-Data.md) | - |
| v5.0.0-14.2.7 | 3 | Retention by class, with old data deleted by itself | Gap | met: jobs delete telemetry, LLM content, recordings, trash, job runs and chat by age; not met: no document gives each class of data a period, and the visit and audit log purges ship with `daysToKeep` 0, which keeps everything | to write: in-process |
| v5.0.0-14.2.8 | 3 | Metadata removed from users' files | Gap | met: images in rich text are written again without it (`service/images.rs` `rich_text_image_bytes`), and Chat redraws a photo unless the sender picks Original; not met: drive files, mail attachments, other uploads, video, PDF and Office files keep theirs, with no question asked | to write: in-process |

## V14.3 Client-side Data Protection

| Requirement | L | Topic | Status | Evidence | Proof |
| --- | --- | --- | --- | --- | --- |
| v5.0.0-14.3.1 | 1 | Client storage wiped when session ends | Gap | no `Clear-Site-Data` in the code; `WebrootVue.qvt.js` `logoutClick` closes the crypto store and push only; drafts (`MoquiLib.js` `drafts`) and the chat outbox (`WebrootChat.js`) stay in `localStorage` | - |
| v5.0.0-14.3.2 | 2 | No-store headers on sensitive responses | Framework | `MoquiDefaultConf.xml` `screen-render` `Cache-Control: no-cache, no-store, must-revalidate, private` by `web/mod.rs` `finish_response`; user files `private, no-store`; `/dav` sets none (likely) | V14DataProtection "v5.0.0-14.3.2: a screen's answer is Cache-Control no-store and never public"; PASS: mr-pass `Shop/ShopCatalog` "the catalog routes are public for a minute only for an anonymous request; ..." |
| v5.0.0-14.3.3 | 2 | Browser storage holds no sensitive data | Gap | likely: chat and mail drafts (`MoquiLib.js` `drafts`) and unsent chat messages (`WebrootChat.js`) in `localStorage`; chat keys in IndexedDB are encrypted (`WebrootCrypto.js`) | - |
