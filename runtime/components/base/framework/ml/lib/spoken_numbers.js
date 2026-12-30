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
// Numbers in words, for a text to speech model that was taught words alone (ml/pocket_tts.js): `spoken(text, language)`
// gives `text` with its dates, times, money, percentages and numbers as they are said, in English, French, German, Spanish,
// Italian or Portuguese; a text in another language is given back as it is. `cardinal(n, language)` is one whole number.
//
// - A number is read as its language writes it: `1,250.75` in English, `1.250,75` in the others (or with a no-break space,
//   in French with any space: elsewhere a plain one is between two numbers).
// - A number of seven digits or more with nothing between them, one that starts with a zero, and digits joined by dashes
//   (a phone number, a reference) are said a digit at a time.
// - English says a plain number from 1100 to 1999 and 2010 to 2099 as a year, `eighteen seventy-two`; German one from 1100
//   to 1999, `achtzehnhundertzweiundsiebzig`.
// - A date is day, month and year; with slashes English reads the month first.
(() => {
    const EN = "zero one two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen sixteen seventeen eighteen nineteen".split(" ")
    const FR = "zéro un deux trois quatre cinq six sept huit neuf dix onze douze treize quatorze quinze seize dix-sept dix-huit dix-neuf".split(" ")
    const DE = "null eins zwei drei vier fünf sechs sieben acht neun zehn elf zwölf dreizehn vierzehn fünfzehn sechzehn siebzehn achtzehn neunzehn".split(" ")
    const ES = "cero uno dos tres cuatro cinco seis siete ocho nueve diez once doce trece catorce quince dieciséis diecisiete dieciocho diecinueve veinte veintiuno veintidós veintitrés veinticuatro veinticinco veintiséis veintisiete veintiocho veintinueve".split(" ")
    const IT = "zero uno due tre quattro cinque sei sette otto nove dieci undici dodici tredici quattordici quindici sedici diciassette diciotto diciannove".split(" ")
    const PT = "zero um dois três quatro cinco seis sete oito nove dez onze doze treze catorze quinze dezesseis dezessete dezoito dezenove".split(" ")
    const TENS = {
        en: "twenty thirty forty fifty sixty seventy eighty ninety".split(" "),
        fr: "vingt trente quarante cinquante soixante soixante quatre-vingt quatre-vingt".split(" "),
        de: "zwanzig dreißig vierzig fünfzig sechzig siebzig achtzig neunzig".split(" "),
        es: "veinte treinta cuarenta cincuenta sesenta setenta ochenta noventa".split(" "),
        it: "venti trenta quaranta cinquanta sessanta settanta ottanta novanta".split(" "),
        pt: "vinte trinta quarenta cinquenta sessenta setenta oitenta noventa".split(" ")
    }
    const ES_HUNDREDS = "ciento doscientos trescientos cuatrocientos quinientos seiscientos setecientos ochocientos novecientos".split(" ")
    const PT_HUNDREDS = "cento duzentos trezentos quatrocentos quinhentos seiscentos setecentos oitocentos novecentos".split(" ")

    const filled = (...parts) => parts.filter((p) => p).join(" ")

    // Each language's number from 1 to 999.
    const BELOW_THOUSAND = {
        en(n) {
            const [h, r] = [Math.floor(n / 100), n % 100]
            const rest = r < 20 ? (r ? EN[r] : "") : TENS.en[Math.floor(r / 10) - 2] + (r % 10 ? `-${EN[r % 10]}` : "")
            return filled(h && `${EN[h]} hundred`, rest)
        },
        fr(n) {
            const [h, r] = [Math.floor(n / 100), n % 100]
            const ten = Math.floor(r / 10)
            const unit = ten === 7 || ten === 9 ? r % 10 + 10 : r % 10
            let rest = r < 20 ? (r ? FR[r] : "") : TENS.fr[ten - 2]
            if (r === 80) rest += "s"
            else if (r >= 20 && unit) rest += (unit === 1 || unit === 11) && ten < 8 ? ` et ${FR[unit]}` : `-${FR[unit]}`
            return filled(h && (h > 1 ? `${FR[h]} cent${r ? "" : "s"}` : "cent"), rest)
        },
        de(n) {
            const [h, r] = [Math.floor(n / 100), n % 100]
            const one = (d) => (d === 1 ? "ein" : DE[d])
            const rest = r < 20 ? (r ? DE[r] : "") : (r % 10 ? `${one(r % 10)}und` : "") + TENS.de[Math.floor(r / 10) - 2]
            return (h ? `${one(h)}hundert` : "") + rest
        },
        es(n) {
            if (n === 100) return "cien"
            const [h, r] = [Math.floor(n / 100), n % 100]
            const rest = r < 30 ? (r ? ES[r] : "") : TENS.es[Math.floor(r / 10) - 2] + (r % 10 ? ` y ${ES[r % 10]}` : "")
            return filled(h && ES_HUNDREDS[h - 1], rest)
        },
        it(n) {
            const [h, r] = [Math.floor(n / 100), n % 100]
            let rest = r < 20 ? (r ? IT[r] : "") : TENS.it[Math.floor(r / 10) - 2]
            if (r >= 20 && r % 10) {
                const unit = r % 10
                rest = (unit === 1 || unit === 8 ? rest.slice(0, -1) : rest) + (unit === 3 ? "tré" : IT[unit])
            }
            return (h ? `${h > 1 ? IT[h] : ""}cento` : "") + rest
        },
        pt(n) {
            if (n === 100) return "cem"
            const [h, r] = [Math.floor(n / 100), n % 100]
            const rest = r < 20 ? (r ? PT[r] : "") : TENS.pt[Math.floor(r / 10) - 2] + (r % 10 ? ` e ${PT[r % 10]}` : "")
            return h && rest ? `${PT_HUNDREDS[h - 1]} e ${rest}` : h ? PT_HUNDREDS[h - 1] : rest
        }
    }

    // Each language's `n` thousands, of 1 to 999.
    const THOUSANDS = {
        en: (words) => `${words} thousand`,
        fr: (words, n) => (n === 1 ? "mille" : `${words.replace(/(cent|vingt)s$/, "$1")} mille`),
        de: (words) => `${words.replace(/eins$/, "ein")}tausend`,
        es: (words, n) => (n === 1 ? "mil" : `${before_noun(words, "es")} mil`),
        it: (words, n) => (n === 1 ? "mille" : `${words.replace(/é$/, "e")}mila`),
        pt: (words, n) => (n === 1 ? "mil" : `${words} mil`)
    }
    const MILLIONS = {
        en: [["million", "million"], ["billion", "billion"]],
        fr: [["million", "millions"], ["milliard", "milliards"]],
        de: [["Million", "Millionen"], ["Milliarde", "Milliarden"]],
        es: [["millón", "millones"], ["mil millones", "mil millones"]],
        it: [["milione", "milioni"], ["miliardo", "miliardi"]],
        pt: [["milhão", "milhões"], ["bilhão", "bilhões"]]
    }
    const ZERO = {en: EN[0], fr: FR[0], de: DE[0], es: ES[0], it: IT[0], pt: PT[0]}

    /** A number's words as they stand before what it counts: `un euro`, `ein Euro`. */
    function before_noun(words, language) {
        if (language === "es") return words.replace(/veintiuno$/, "veintiún").replace(/uno$/, "un")
        if (language === "it") return words === "uno" ? "un" : words
        if (language === "de") return words.replace(/eins$/, "ein")
        return words
    }

    /** A whole number from 0 to 999,999,999,999 in words. */
    function cardinal(n, language) {
        if (n === 0) return ZERO[language]
        const small = BELOW_THOUSAND[language]
        const parts = []
        for (const [index, size] of [[1, 1e9], [0, 1e6]]) {
            const count = Math.floor(n / size) % 1000
            if (!count) continue
            const words = language === "de" && count === 1 ? "eine" : before_noun(small(count), language)
            const [one, many] = MILLIONS[language][index]
            parts.push(language === "es" && index === 1 && count === 1 ? one : `${words} ${count === 1 ? one : many}`)
        }
        const thousands = Math.floor(n / 1000) % 1000
        const rest = n % 1000
        const low = [thousands ? THOUSANDS[language](small(thousands), thousands) : "", rest ? small(rest) : ""]
        // German and Italian write it in one word, and Portuguese joins a last part of one word with `e`
        if (language === "de" || language === "it") parts.push(low.join(""))
        else if (language === "pt" && thousands && rest && (rest < 100 || rest % 100 === 0)) parts.push(low.join(" e "))
        else parts.push(filled(...low))
        return filled(...parts)
    }

    const one_by_one = (digits, language) => Array.from(digits.replace(/\D/g, ""), (d) => cardinal(+d, language)).join(" ")

    /** A year, or a plain number that looks like one. */
    function year(n, language) {
        const [century, rest] = [Math.floor(n / 100), n % 100]
        if (language === "en" && ((n >= 1100 && n < 2000) || (n >= 2010 && n < 2100))) {
            return `${cardinal(century, "en")} ${rest ? (rest < 10 ? "oh " : "") + cardinal(rest, "en") : "hundred"}`
        }
        if (language === "de" && n >= 1100 && n < 2000) return `${cardinal(century, "de")}hundert${rest ? cardinal(rest, "de") : ""}`
        return cardinal(n, language)
    }

    const POINT = {en: "point", fr: "virgule", de: "Komma", es: "coma", it: "virgola", pt: "vírgula"}

    /** A number's whole part and decimals, as text: `["1250", "75"]`. */
    function split_number(text, language) {
        const [whole, decimals] = language === "en" ? text.split(".") : text.split(",")
        return [whole.replace(/\D/g, ""), decimals || ""]
    }

    function number(text, language) {
        const [whole, decimals] = split_number(text, language)
        const plain = whole === text
        if (whole.length > 12 || (plain && (whole.length >= 7 || (whole.length > 1 && whole[0] === "0")))) return one_by_one(text, language)
        const words = plain && whole.length === 4 ? year(+whole, language) : cardinal(+whole, language)
        if (!decimals) return words
        const as_number = language !== "en" && decimals.length <= 2 && decimals[0] !== "0"
        return `${words} ${POINT[language]} ${as_number ? cardinal(+decimals, language) : one_by_one(decimals, language)}`
    }

    const MONTHS = {
        en: "January February March April May June July August September October November December".split(" "),
        fr: "janvier février mars avril mai juin juillet août septembre octobre novembre décembre".split(" "),
        de: "Januar Februar März April Mai Juni Juli August September Oktober November Dezember".split(" "),
        es: "enero febrero marzo abril mayo junio julio agosto septiembre octubre noviembre diciembre".split(" "),
        it: "gennaio febbraio marzo aprile maggio giugno luglio agosto settembre ottobre novembre dicembre".split(" "),
        pt: "janeiro fevereiro março abril maio junho julho agosto setembro outubro novembro dezembro".split(" ")
    }

    // German's and English's ordinals: `dritten`, `twenty-first`.
    const german_ordinal = (n) => ({1: "ersten", 3: "dritten", 7: "siebten", 8: "achten"})[n] || cardinal(n, "de") + (n < 20 ? "ten" : "sten")
    function english_ordinal(n) {
        const odd = {one: "first", two: "second", three: "third", five: "fifth", eight: "eighth", nine: "ninth", twelve: "twelfth"}
        return cardinal(n, "en").replace(/[a-z]+$/, (last) => odd[last] || (last.endsWith("y") ? `${last.slice(0, -1)}ieth` : `${last}th`))
    }
    const french_ordinal = (n) => n === 1 ? "premier" : `${cardinal(n, "fr").replace(/e$/, "").replace(/cinq$/, "cinqu").replace(/neuf$/, "neuv").replace(/s$/, "")}ième`

    function date(day, month, y, language) {
        const name = MONTHS[language][month - 1]
        const said = year(y, language)
        if (language === "en") return `${name} ${english_ordinal(day)}, ${said}`
        if (language === "de") return `${german_ordinal(day)} ${name} ${said}`
        const first = {fr: "premier", it: "primo", pt: "primeiro"}[language]
        const d = day === 1 && first ? first : cardinal(day, language)
        return language === "es" || language === "pt" ? `${d} de ${name} de ${said}` : `${d} ${name} ${said}`
    }

    function time(hour, minute, language) {
        const [h, m] = [cardinal(hour, language), cardinal(minute, language)]
        switch (language) {
            case "en": return minute ? `${h} ${minute < 10 ? "oh " : ""}${m}` : `${h} o'clock`
            case "fr": return `${hour === 1 ? "une heure" : `${h.replace(/un$/, "une")} heures`}${minute ? ` ${m}` : ""}`
            case "de": return `${before_noun(h, "de")} Uhr${minute ? ` ${m}` : ""}`
            default: {
                const feminine = language === "it" ? h.replace(/^uno$/, "una") : h.replace(/uno$/, "una").replace(/um$/, "uma").replace(/dois$/, "duas")
                return minute ? `${feminine} ${language === "es" ? "y" : "e"} ${m}` : feminine
            }
        }
    }

    // One and many of each currency, then one and many of its hundredth.
    const MONEY = {
        en: {"€": ["euro", "euros", "cent", "cents"], $: ["dollar", "dollars", "cent", "cents"], "£": ["pound", "pounds", "penny", "pence"], and: "and"},
        fr: {"€": ["euro", "euros", "centime", "centimes"], $: ["dollar", "dollars", "cent", "cents"], "£": ["livre", "livres", "penny", "pence"], and: "et"},
        de: {"€": ["Euro", "Euro", "Cent", "Cent"], $: ["Dollar", "Dollar", "Cent", "Cent"], "£": ["Pfund", "Pfund", "Penny", "Pence"], and: "und"},
        es: {"€": ["euro", "euros", "céntimo", "céntimos"], $: ["dólar", "dólares", "centavo", "centavos"], "£": ["libra", "libras", "penique", "peniques"], and: "con"},
        it: {"€": ["euro", "euro", "centesimo", "centesimi"], $: ["dollaro", "dollari", "centesimo", "centesimi"], "£": ["sterlina", "sterline", "penny", "pence"], and: "e"},
        pt: {"€": ["euro", "euros", "cêntimo", "cêntimos"], $: ["dólar", "dólares", "centavo", "centavos"], "£": ["libra", "libras", "péni", "pence"], R$: ["real", "reais", "centavo", "centavos"], and: "e"}
    }

    function money(sign, text, language) {
        const [one, many, cent, cents] = MONEY[language][sign] || MONEY[language].$
        const [whole, decimals] = split_number(text, language)
        if (decimals.length === 1 || decimals.length > 2 || whole.length > 12) return `${number(text, language)} ${many}`
        const counted = (n, a, b) => `${before_noun(cardinal(n, language), language)} ${n === 1 ? a : b}`
        const small = +decimals ? counted(+decimals, cent, cents) : ""
        if (!+whole && small) return small
        return counted(+whole, one, many) + (small ? ` ${MONEY[language].and} ${small}` : "")
    }

    const PERCENT = {en: "percent", fr: "pour cent", de: "Prozent", es: "por ciento", it: "per cento", pt: "por cento"}

    function spoken(text, language) {
        if (!TENS[language]) return text
        const s = "[ \\u00a0\\u202f]"
        const NUMBER = language === "en" ? "\\d{1,3}(?:,\\d{3})+(?:\\.\\d+)?|\\d+(?:\\.\\d+)?" : `\\d{1,3}(?:(?:\\.|${language === "fr" ? s : "[\\u00a0\\u202f]"})\\d{3})+(?!\\d)(?:,\\d+)?|\\d+(?:,\\d+)?`
        const SIGN = "R\\$|[€$£]"
        const valid = (d, m) => d >= 1 && d <= 31 && m >= 1 && m <= 12
        const rules = [
            [/(?<!\d)(\d{4})-(\d{2})-(\d{2})(?!\d)/g, (all, y, m, d) => (valid(+d, +m) ? date(+d, +m, +y, language) : all)],
            [/(?<!\d)(\d{1,2})([/.])(\d{1,2})\2(\d{4})(?!\d)/g, (all, a, _, b, y) => {
                const [d, m] = language === "en" && _ === "/" ? [+b, +a] : [+a, +b]
                return valid(d, m) ? date(d, m, +y, language) : all
            }],
            [new RegExp(`(?<!\\d)([01]?\\d|2[0-3])(?::|${s}?h${s}?)([0-5]\\d)(?!\\d)(${s}?Uhr)?`, "g"), (_, h, m) => time(+h, +m, language)],
            [new RegExp(`(${SIGN})${s}?(${NUMBER})`, "g"), (_, sign, n) => money(sign, n, language)],
            [new RegExp(`(${NUMBER})${s}?(${SIGN})`, "g"), (_, n, sign) => money(sign, n, language)],
            [new RegExp(`(${NUMBER})${s}?%`, "g"), (_, n) => `${number(n, language)} ${PERCENT[language]}`]
        ]
        if (language === "en") rules.push([/(?<!\d)(\d{1,3})(?:st|nd|rd|th)\b/g, (_, n) => english_ordinal(+n)])
        if (language === "fr") rules.push([/(?<!\d)(\d{1,3})(?:er|ère|e|ème)(?!\p{L})/gu, (_, n) => french_ordinal(+n)])
        if (language === "de") rules.push([new RegExp(`(?<!\\d)(\\d{1,2})\\.(?=${s}?(?:${MONTHS.de.join("|")}))`, "g"), (_, n) => german_ordinal(+n)])
        // digits joined by dashes; then any number left, apart from a letter it touches
        rules.push([/\d+(?:-\d+)+/g, (n) => one_by_one(n, language)])
        rules.push([new RegExp(`(\\p{L})?(${NUMBER})(?=(\\p{L})?)`, "gu"), (_, before, n, after) =>
            `${before ? `${before} ` : ""}${number(n, language)}${after ? " " : ""}`])
        return rules.reduce((said, [pattern, words]) => said.replace(pattern, words), String(text))
    }

    return {spoken, cardinal}
})()
