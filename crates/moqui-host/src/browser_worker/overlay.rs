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

//! Pointing (plans/archive/Assist-Presenter.md §2.7, D21): a pointer, an outline and a short label drawn over an
//! element in the content tab, so it is in the picture every viewer and a recording get, and the act preview before a
//! click or a typed value. The functions run in an isolated world of the page (`Page.createIsolatedWorld`), on the
//! element resolved there, so the page's own scripts never call them; the drawing is a closed shadow root on `<html>`
//! that is removed after its time.

/// The name of the worker's isolated world.
pub(crate) const WORLD: &str = "moqui-presenter";

/// `function(label, ms)` called on an element: scroll it into view, then draw the outline, the pointer at its centre
/// and the label for `ms` milliseconds. Answers `{x, y}`, the centre in CSS pixels of the viewport.
pub(crate) const POINT_FN: &str = r#"function (label, ms) {
  this.scrollIntoView({ block: 'center', inline: 'center', behavior: 'instant' });
  const r = this.getBoundingClientRect();
  const old = document.documentElement.querySelector(':scope > moqui-presenter-overlay');
  if (old) old.remove();
  const host = document.createElement('moqui-presenter-overlay');
  host.style.cssText = 'position:fixed;inset:0;pointer-events:none;z-index:2147483647;display:block';
  const root = host.attachShadow({ mode: 'closed' });
  const box = document.createElement('div');
  box.style.cssText = 'position:fixed;border:3px solid #e8590c;border-radius:6px;box-shadow:0 0 0 4px rgba(232,89,12,.25);' +
    `left:${r.left - 4}px;top:${r.top - 4}px;width:${r.width + 2}px;height:${r.height + 2}px`;
  const cx = r.left + r.width / 2, cy = r.top + r.height / 2;
  const pointer = document.createElement('div');
  pointer.style.cssText = `position:fixed;left:${cx}px;top:${cy}px;width:0;height:0;border-left:10px solid transparent;` +
    'border-right:10px solid transparent;border-bottom:22px solid #e8590c;transform:rotate(-30deg);transform-origin:0 0';
  root.append(box, pointer);
  if (label) {
    const tag = document.createElement('div');
    tag.textContent = String(label).slice(0, 80);
    tag.style.cssText = 'position:fixed;font:600 14px system-ui,sans-serif;color:#fff;background:#e8590c;' +
      `padding:3px 8px;border-radius:4px;left:${Math.max(4, r.left)}px;top:${r.bottom + 8 > innerHeight - 30 ? r.top - 30 : r.bottom + 8}px`;
    root.append(tag);
  }
  document.documentElement.append(host);
  setTimeout(() => host.remove(), Math.max(0, Number(ms) || 0));
  return { x: cx, y: cy };
}"#;

/// `function()` called on an element: what an act must know of it. Answers `{tag, type, autocomplete, checked,
/// disabled, editable}`.
pub(crate) const DESCRIBE_FN: &str = r#"function () {
  const tag = (this.tagName || '').toLowerCase();
  return {
    tag,
    type: (this.getAttribute && (this.getAttribute('type') || '') || '').toLowerCase(),
    autocomplete: (this.getAttribute && (this.getAttribute('autocomplete') || '') || '').toLowerCase(),
    name: (this.getAttribute && (this.getAttribute('name') || '') || '').toLowerCase(),
    checked: 'checked' in this ? !!this.checked : (this.getAttribute && this.getAttribute('aria-checked') === 'true'),
    disabled: !!this.disabled,
    editable: tag === 'input' || tag === 'textarea' || !!this.isContentEditable,
  };
}"#;

/// `function(value)` called on a `<select>`: choose the option whose label or value is `value`, then send `input` and
/// `change`. Answers the chosen label, or null when none matched.
pub(crate) const SELECT_FN: &str = r#"function (value) {
  const want = String(value).trim().toLowerCase();
  const options = Array.from(this.options || []);
  const found = options.find(o => o.label.trim().toLowerCase() === want || o.value.toLowerCase() === want)
    || options.find(o => o.label.trim().toLowerCase().includes(want));
  if (!found) return null;
  this.value = found.value;
  this.dispatchEvent(new Event('input', { bubbles: true }));
  this.dispatchEvent(new Event('change', { bubbles: true }));
  return found.label;
}"#;

/// `function()` called on an element: focus it and select its text, so an insert replaces what is there.
pub(crate) const FOCUS_FN: &str = r#"function () {
  this.scrollIntoView({ block: 'center', inline: 'center', behavior: 'instant' });
  this.focus();
  if (typeof this.select === 'function') { try { this.select(); } catch (e) {} }
  else if (this.isContentEditable) { const s = getSelection(); const r = document.createRange(); r.selectNodeContents(this); s.removeAllRanges(); s.addRange(r); }
  return true;
}"#;

/// An expression for the isolated world: find `text` (case-insensitive) in the page's visible text, scroll its
/// element into view and outline it briefly. Answers the element's text around it, or null. What a read leaves out
/// ([`super::axtree::KEPT_MARK`]) is not looked at.
#[must_use]
pub(crate) fn find_expression(text: &str) -> String {
    let needle = serde_json::Value::String(text.to_lowercase()).to_string();
    format!(
        r#"(() => {{
  const needle = {needle};
  const walker = document.createTreeWalker(document.body || document.documentElement, NodeFilter.SHOW_TEXT);
  for (let node = walker.nextNode(); node; node = walker.nextNode()) {{
    const value = node.nodeValue || '';
    if (!value.toLowerCase().includes(needle)) continue;
    const el = node.parentElement;
    if (!el || !el.getClientRects().length || el.closest('[data-picture-kept]')) continue;
    el.scrollIntoView({{ block: 'center', behavior: 'instant' }});
    return value.trim().slice(0, 200);
  }}
  return null;
}})()"#
    )
}

/// The reason an element may not be typed into or acted on by the agent: a password, a one-time code or a card
/// number (plans/archive/Assist-Presenter.md §2.8, D10), judged by its `type`, `autocomplete` and `name` from
/// [`DESCRIBE_FN`].
#[must_use]
pub(crate) fn secret_field(kind: &str, autocomplete: &str, name: &str) -> bool {
    const SECRET_AUTOCOMPLETE: [&str; 7] = [
        "current-password",
        "new-password",
        "one-time-code",
        "cc-number",
        "cc-csc",
        "cc-exp",
        "webauthn",
    ];
    kind == "password"
        || autocomplete
            .split_whitespace()
            .any(|token| SECRET_AUTOCOMPLETE.contains(&token))
        || ["password", "passwd", "otp", "cvv", "cvc", "cardnumber"]
            .iter()
            .any(|word| name.contains(word))
}
