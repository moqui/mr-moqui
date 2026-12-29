// Date-period text: the labels and descriptions of ec.user (host/user.rs) and the HTML and QVT filter summaries that use them.
spec({ database: false });

function readModule(file) {
    return runInContext(ec.resource.getLocationText("component://framework/template/screen/" + file), {});
}

// The ScreenSupport helpers a runtime takes as source (parseOrder, stepLinks, formDefaultsSource); the macro tables are not compiled here.
function support() {
    const S = readModule('ScreenSupport.js')({});
    return { anyMacros: () => ({}), allElements: [], opaqueElements: [], parseOrder: S.parseOrder, stepLinks: S.stepLinks, formDefaultsSource: S.formDefaultsSource };
}

function datePeriodSummary(mode, values, expectedArgs) {
    const factory = readModule(`Screen${mode}.js`);
    const module = factory({ stmt: fn => fn, noops: () => ({}) }, support());
    const context = { ec: {
        context: { get: key => values[key] ?? null },
        l10n: {
            localize: text => ({ 'from##period': 'from', 'to##period': 'to' })[text] || text,
            format: (value, format) => {
                assert.equal(format, 'yyyy-MM-dd');
                return new Date(value).toISOString().slice(0, 10);
            }
        },
        user: { getPeriodDescription: (...args) => {
            assert.deepEqual(args, expectedArgs);
            return 'described';
        } }
    } };
    runInContext(module.runtime, context);
    return context[`$mq${mode}`].valueText({ name: 'date-period', parent: {
        parent: { attrs: { name: 'entryDate' } }
    } });
}

// The summary is ec.user.getPeriodDescription's text, with the period lower-cased and a missing offset as 0.
function datePeriodDescribed(mode) {
    assert.equal(datePeriodSummary(mode, { entryDate_period: '30D', entryDate_poffset: '-3' }, ['30d', '-3', '']), 'described');
    assert.equal(datePeriodSummary(mode, { entryDate_period: 'month', entryDate_pdate: '2026-10-17' }, ['month', '0', '2026-10-17']), 'described');
}

function datePeriodAbsent(mode) {
    assert.equal(datePeriodSummary(mode, {}), '');
    assert.equal(datePeriodSummary(mode, { entryDate_from: Date.UTC(2026, 0, 1), entryDate_thru: Date.UTC(2026, 0, 31) }),
        'From 2026-01-01 to 2026-01-31');
}

// with no database a `##period` suffix may stay on the words: the text has no message row to read
const plain = (text) => text.replace(/##period/g, '');

feature("Html: date-period summary is the period's description", { expect() { datePeriodDescribed("Html"); } });
feature("Qvt: date-period summary is the period's description", { expect() { datePeriodDescribed("Qvt"); } });
feature("Html: absent period falls through to explicit date bounds, not null/undefined text", { expect() { datePeriodAbsent("Html"); } });
feature("Qvt: absent period falls through to explicit date bounds, not null/undefined text", { expect() { datePeriodAbsent("Qvt"); } });

feature("A period label names the range: counts multiplied out, singular periods ago or in", {
    expect() {
        const label = (period, offset) => ec.user.getPeriodLabel(period, offset);
        const expected = [
            ['30d', '-3', 'Last 90 Days'], ['30d', '-1', 'Last 30 Days'], ['7d', '-2', 'Last 14 Days'],
            ['7d', '0', 'Next 7 Days'], ['30d', '1', 'Next 60 Days'], ['30d', '2', 'Next 90 Days'],
            ['7r', '0', '±7 Days'], ['30r', '-3', '±90 Days'],
            ['weeks', '-1', 'This Week'], ['weeks', '0', 'This Week'], ['weeks', '-3', 'Last 3 Weeks'], ['months', '-12', 'Last 12 Months'],
            ['months', '2', 'Next 2 Months'],
            ['day', '0', 'Today'], ['day', '-1', 'Yesterday'], ['day', '1', 'Tomorrow'], ['day', '-3', '3 Days Ago'], ['day', '2', 'In 2 Days'],
            ['', '-1', 'Yesterday'],
            ['week', '-1', 'Last Week'], ['month', '0', 'This Month'], ['quarter', '1', 'Next Quarter'], ['year', '-1', 'Last Year'],
            ['month', '-3', '3 Months Ago'], ['quarter', '-2', '2 Quarters Ago'], ['year', '2', 'In 2 Years'], ['MONTH', null, 'This Month']
        ];
        for (const [period, offset, text] of expected) assert.equal(label(period, offset), text, `${period} ${offset}`);
    }
});

feature("A period description is the label, the basis date and the dates it covers, the end inclusive", {
    expect() {
        assert.equal(plain(ec.user.getPeriodDescription('30d', '-3', '2026-10-17')), 'Last 90 Days from 2026-10-17 (2026-07-20 to 2026-10-17)');
        assert.equal(plain(ec.user.getPeriodDescription('month', '-3', '2026-10-17')), '3 Months Ago from 2026-10-17 (2026-07-01 to 2026-07-31)');
        assert.equal(plain(ec.user.getPeriodDescription('months', '-3', '2026-10-17')), 'Last 3 Months from 2026-10-17 (2026-08-01 to 2026-10-31)');
    }
});

feature("A period range by base name is [from, thru) in Timestamps: a thru day takes in that day", {
    expect() {
        const at = (text) => ec.user.timestampMillis(ec.l10n.parseTimestamp(text, "yyyy-MM-dd HH:mm:ss.SSS"))
        const millis = (range) => range.map((value) => value == null ? null : ec.user.timestampMillis(value))
        assert.deepEqual(millis(ec.user.getPeriodRange("d", { d_from: "2026-11-01", d_thru: "2026-11-30" })),
            [at("2026-11-01 00:00:00.000"), at("2026-12-01 00:00:00.000")])
        assert.deepEqual(millis(ec.user.getPeriodRange("d", { d_thru: "2026-12-31" })), [null, at("2027-01-01 00:00:00.000")])
        assert.deepEqual(millis(ec.user.getPeriodRange("d", { d_from: "2026-11-01 08:30", d_thru: "2026-11-01 17:00" })),
            [at("2026-11-01 08:30:00.000"), at("2026-11-01 17:00:00.000")])
        assert.deepEqual(millis(ec.user.getPeriodRange("d", { d_from: "not a date" })), [null, null])
        // a day that is not one is null, not rolled over to the next real date
        assert.deepEqual(millis(ec.user.getPeriodRange("d", { d_from: "2026-02-30", d_thru: "2026-13-01" })), [null, null])
        // a chosen period wins over from and thru
        assert.deepEqual(millis(ec.user.getPeriodRange("d", { d_period: "month", d_pdate: "2026-10-17", d_from: "2026-01-01" })),
            [at("2026-10-01 00:00:00.000"), at("2026-11-01 00:00:00.000")])
    }
});

feature("A period's last date is its last instant's, over a 23-hour day too", {
    expect() {
        const zone = ec.user.timeZone
        try {
            ec.user.setTimeZone("America/Chicago")
            // 2026-03-08 is the spring change of clocks in Chicago: the day is 23 hours long
            assert.equal(plain(ec.user.getPeriodDescription("day", "0", "2026-03-08")), "Today from 2026-03-08 (2026-03-08 to 2026-03-08)")
            assert.equal(plain(ec.user.getPeriodDescription("7d", "-1", "2026-03-08")), "Last 7 Days from 2026-03-08 (2026-03-02 to 2026-03-08)")
        } finally {
            if (zone) ec.user.setTimeZone(zone)
        }
    }
});
