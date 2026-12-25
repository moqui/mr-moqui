// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
import test from 'node:test';
import assert from 'node:assert/strict';
import { createRequire } from 'node:module';

const require = createRequire(import.meta.url);
const telemetry = require('../js/telemetry.js');

test('telemetry.js defaults to off and emits nothing', () => {
    const em = telemetry.createEmitter();
    assert.equal(em.getLevel(), 'off');
    em.start('example:Task/a1');
    em.end('example:Task/a1', 'ok');
    em.search('catalog', 3);
    assert.equal(em.snapshot().length, 0);
});

test('telemetry.js forwards to moqui.rum and drops queue on opt-out', () => {
    const rumEvents = [];
    const rumFinishes = [];
    let discarded = 0;
    const fakeRoot = {
        moqui: {
            rum: {
                level: 'interaction',
                beginTask(code) {
                    return {
                        ready() {},
                        step() {},
                        back() {},
                        input() {},
                        key() {},
                        pointer() {},
                        wait() {},
                        discard() { discarded++; },
                        finish(outcome, reason) { rumFinishes.push({ code, outcome, reason }); }
                    };
                },
                event(name, attrs) { rumEvents.push({ name, attrs }); }
            }
        }
    };

    let t = 500;
    const em = telemetry.createEmitter({ root: fakeRoot, now: () => t, tasks: ['example:Task/a1'] });
    assert.equal(em.getLevel(), 'interaction');

    em.start('example:Task/a1');
    em.step('example:Task/a1');
    em.waitStart('example:Task/a1');
    t += 40;
    em.waitEnd('example:Task/a1');
    t += 60;
    em.end('example:Task/a1', 'ok');

    assert.equal(em.snapshot().length, 1);
    assert.equal(rumFinishes.length, 1);
    assert.equal(rumFinishes[0].outcome, 'ok');
    assert.equal(em.snapshot()[0].attributes['moqui.wait.ms'], 40);
    assert.equal(em.snapshot()[0].attributes['moqui.active.ms'], 60);

    em.search('items', 12, false);
    assert.equal(rumEvents.length, 1);
    assert.equal(rumEvents[0].attrs['moqui.search.results'], '11-100');

    // Start an in-flight task then opt out -> active discarded & pending queue cleared
    em.start('example:Task/a1');
    em.setLevel('off');
    assert.equal(em.snapshot().length, 0);
    assert.equal(em.isActive('example:Task/a1'), false);
    assert.equal(discarded, 1);
});

test('telemetry.js rejects PII/free-form reasons and bounds queue to 512', () => {
    const em = telemetry.createEmitter({ level: 'interaction' });
    assert.equal(em.safeCode('user@example.com'), null);
    assert.equal(em.safeCode('1234567'), null);
    assert.equal(em.safeCode('contains space'), null);
    assert.equal(em.safeCode('valid_code:1'), 'valid_code:1');

    em.start('example:Task/a2');
    em.end('example:Task/a2', 'failed', 'user@example.com');
    const [rec] = em.drain();
    assert.equal(rec.attributes['moqui.attempt.reason'], 'unknown');

    for (let i = 1; i <= 550; i++) em.widgetClick('w_' + i, 'home');
    assert.equal(em.snapshot().length, 512);
    assert.equal(em.snapshot()[0].attributes['app.widget.id'], 'w_39');
});
