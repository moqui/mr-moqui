// The page side of a journey (journey.rs, docs/dev/JS-Test-Client.md "Journeys"), evaluated in each new document of a
// journey's page: the layout shifts and long tasks since the step began, whether the page is quiet, and the boxes of
// the outline's regions and controls, which the host put in window.__moquiJourneyEls by their DOM nodes.
(function () {
    if (window.__moquiJourney) return;
    const J = { cls: 0, shifts: 0, longTasks: 0 };
    Object.defineProperty(window, "__moquiJourney", { value: J, configurable: true });
    try {
        new PerformanceObserver((list) => {
            for (const entry of list.getEntries()) {
                if (entry.hadRecentInput) continue;
                J.cls += entry.value;
                J.shifts++;
            }
        }).observe({ type: "layout-shift", buffered: true });
    } catch (e) { /* no layout-shift entries in this browser */ }
    try {
        new PerformanceObserver((list) => { J.longTasks += list.getEntries().length; })
            .observe({ type: "longtask", buffered: true });
    } catch (e) { /* no long task entries in this browser */ }
    J.reset = () => { J.cls = 0; J.shifts = 0; J.longTasks = 0; };

    const SPINNER = ".q-spinner, .q-skeleton, .q-inner-loading, [role=progressbar], [aria-busy=true], .spinner, .spinner-border";
    const shown = (el) => {
        const r = el.getBoundingClientRect();
        return r.width > 0 && r.height > 0 && getComputedStyle(el).visibility !== "hidden";
    };
    const frame = () => new Promise((resolve) => requestAnimationFrame(() => resolve()));
    // Two frames with no layout shift: then the running finite animations and the spinners shown.
    J.quiet = async () => {
        const before = J.shifts;
        await frame();
        await frame();
        const animations = document.getAnimations ? document.getAnimations().filter((a) => {
            if (a.playState !== "running" || !a.effect) return false;
            const end = a.effect.getComputedTiming().endTime;
            return Number.isFinite(end);
        }).length : 0;
        const spinners = Array.from(document.querySelectorAll(SPINNER)).filter(shown).length;
        return { animations, spinners, shifted: J.shifts !== before };
    };

    // The boxes of the elements 0..count, in page coordinates, with what the layout checks read.
    J.measure = (count) => {
        const els = window.__moquiJourneyEls || [];
        const root = document.scrollingElement || document.documentElement;
        const items = [];
        for (let i = 0; i < count; i++) {
            const el = els[i];
            if (!el || !el.getBoundingClientRect) { items.push(null); continue; }
            const r = el.getBoundingClientRect();
            const cs = getComputedStyle(el);
            let inScroller = false;
            for (let p = el.parentElement; p && p !== document.body && p !== document.documentElement; p = p.parentElement) {
                const ps = getComputedStyle(p);
                if (/(auto|scroll)/.test(ps.overflowX + " " + ps.overflowY)) { inScroller = true; break; }
            }
            const ancestors = [];
            for (let j = 0; j < count; j++) {
                if (j !== i && els[j] && els[j] !== el && els[j].contains && els[j].contains(el)) ancestors.push(j);
            }
            items.push({
                x: r.left + window.scrollX, y: r.top + window.scrollY, w: r.width, h: r.height,
                overflowHidden: /(hidden|clip)/.test(cs.overflowX), scrollW: el.scrollWidth, clientW: el.clientWidth,
                ellipsis: cs.textOverflow === "ellipsis", hasText: !!String(el.innerText || "").trim(),
                inline: cs.display === "inline", inScroller, ancestors,
                visible: cs.visibility !== "hidden" && r.width > 0 && r.height > 0,
            });
        }
        delete window.__moquiJourneyEls;
        return {
            innerWidth: window.innerWidth, innerHeight: window.innerHeight,
            scrollWidth: root.scrollWidth, scrollHeight: root.scrollHeight,
            cls: J.cls, longTasks: J.longTasks, items,
        };
    };
})();
