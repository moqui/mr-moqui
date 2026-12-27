/* This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License. */
// For the page tests with Vue: settled(rounds) is there once what a change brings is drawn, which is Vue's next tick and the timers
// of 0 ms set by then, and what those bring, `rounds` times. Load it with the scripts of browser.runInPage.
"use strict";
(function (g) {
    // A timer of 0 ms asked for out of a message: the browser holds back for 4 ms each those that timers ask for one after another.
    const tick = () => new Promise((resolve) => {
        const { port1, port2 } = new MessageChannel();
        port1.onmessage = () => { port1.close(); setTimeout(resolve, 0); };
        port2.postMessage(0);
    });
    g.settled = async (rounds) => {
        for (let i = 0; i < (rounds || 4); i++) { await Vue.nextTick(); await tick(); }
        // Vue leaves alone an event that comes in the millisecond in which its listener was set
        await new Promise((resolve) => setTimeout(resolve, 2));
    };
})(globalThis);
