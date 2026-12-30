#!/usr/bin/env node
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

// CL-REDUCER, JavaScript half (plan 14 §8): run the agent-code-sync block of Workbench.qvue on every vector in
// tests/fixtures/agent-code/reducer/. The Rust half is crates/moqui-client/src/code/tests.rs. Exit 1 on a mismatch.
'use strict';
const fs = require('fs');
const path = require('path');
const assert = require('assert');

const root = path.resolve(__dirname, '..');
const qvue = fs.readFileSync(path.join(root, 'runtime/components/base/agent-code/screen/AgentCode/Workbench.qvue'), 'utf8');
const begin = qvue.indexOf('// BEGIN agent-code-sync');
const end = qvue.indexOf('// END agent-code-sync');
if (begin < 0 || end < begin) { console.error('check-reducer: no agent-code-sync block in Workbench.qvue'); process.exit(1); }
const Sync = new Function(qvue.slice(begin, end) + '\nreturn AgentCodeSync;')();

const dir = path.join(root, 'tests/fixtures/agent-code/reducer');
const files = fs.readdirSync(dir).filter(name => name.endsWith('.json')).sort();
let faults = 0;
for (const name of files) {
    const vector = JSON.parse(fs.readFileSync(path.join(dir, name), 'utf8'));
    try {
        let state;
        let resume;
        if (vector.reducer === 'shell') {
            state = Sync.newShell();
            vector.steps.forEach((step, n) => {
                const effect = Sync.applyShell(state, step.item);
                assert.strictEqual(effect, step.effect || 'none', `step ${n}`);
            });
            resume = Sync.shellResume(state);
        } else if (vector.reducer === 'thread') {
            state = Sync.newThread(vector.threadId);
            vector.steps.forEach(step => Sync.applyThread(state, step.item));
            resume = Sync.threadResume(state);
        } else {
            throw new Error(`no reducer ${vector.reducer}`);
        }
        assert.deepStrictEqual(JSON.parse(JSON.stringify(state)), vector.expect.state);
        assert.deepStrictEqual(resume, vector.expect.resume);
    } catch (err) {
        faults++;
        console.error(`${name}: ${err.message}`);
    }
}
if (files.length < 10) { faults++; console.error('check-reducer: the vectors are missing'); }
// The view twins (plan 14 §1.2): the Rust half is crates/moqui-tui/src/code/tests.rs.
const views = path.join(root, 'tests/fixtures/agent-code/views');
const viewFiles = fs.readdirSync(views).filter(name => name.endsWith('.json')).sort();
for (const name of viewFiles) {
    const vector = JSON.parse(fs.readFileSync(path.join(views, name), 'utf8'));
    try {
        if (vector.name !== 'board-groups') throw new Error(`no view ${vector.name}`);
        assert.deepStrictEqual(Sync.boardGroups(vector.state), vector.expect);
    } catch (err) {
        faults++;
        console.error(`${name}: ${err.message}`);
    }
}
if (!viewFiles.length) { faults++; console.error('check-reducer: the view vectors are missing'); }
console.log(`reducer vectors: ${files.length} run, view vectors: ${viewFiles.length} run, ${faults} faults`);
process.exit(faults ? 1 : 0);
