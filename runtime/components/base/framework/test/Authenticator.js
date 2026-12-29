// An authenticator app for specs: the code (RFC 6238, SHA1, 6 digits, 30 seconds) of a secret in base32, now or at a time in
// milliseconds. The server has no such function for a script, as it only checks codes.
function code(secret, at = Date.now()) {
    const rotate = (word, by) => ((word << by) | (word >>> (32 - by))) >>> 0
    const sha1 = bytes => {
        const state = [0x67452301, 0xefcdab89, 0x98badcfe, 0x10325476, 0xc3d2e1f0]
        const padded = bytes.concat(0x80, Array((119 - (bytes.length % 64)) % 64).fill(0), 0, 0, 0, 0)
        for (const by of [24, 16, 8, 0]) padded.push(((bytes.length * 8) >>> by) & 255)
        for (let at = 0; at < padded.length; at += 64) {
            const words = []
            for (let i = 0; i < 80; i++)
                words.push(i < 16
                    ? [0, 1, 2, 3].reduce((word, b) => ((word << 8) | padded[at + i * 4 + b]) >>> 0, 0)
                    : rotate(words[i - 3] ^ words[i - 8] ^ words[i - 14] ^ words[i - 16], 1))
            let [a, b, c, d, e] = state
            for (let i = 0; i < 80; i++) {
                const [mix, constant] = i < 20 ? [(b & c) | (~b & d), 0x5a827999] : i < 40 ? [b ^ c ^ d, 0x6ed9eba1]
                    : i < 60 ? [(b & c) | (b & d) | (c & d), 0x8f1bbcdc] : [b ^ c ^ d, 0xca62c1d6]
                const next = (rotate(a, 5) + (mix >>> 0) + e + constant + words[i]) % 4294967296
                ;[a, b, c, d, e] = [next, a, rotate(b, 30), c, d]
            }
            ;[a, b, c, d, e].forEach((word, i) => { state[i] = (state[i] + word) % 4294967296 })
        }
        return state.flatMap(word => [24, 16, 8, 0].map(by => (word >>> by) & 255))
    }
    const bits = Array.from(secret, letter => "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567".indexOf(letter).toString(2).padStart(5, "0")).join("")
    const key = bits.match(/.{8}/g).map(byte => parseInt(byte, 2))
    const pad = by => Array.from({length: 64}, (_, i) => (key[i] || 0) ^ by)
    const step = Math.floor(at / 30000)
    const mac = sha1(pad(0x5c).concat(sha1(pad(0x36).concat([0, 0, 0, 0], [24, 16, 8, 0].map(by => (step >>> by) & 255)))))
    const offset = mac[19] & 15
    const number = [0, 1, 2, 3].reduce((word, i) => word * 256 + (i ? mac[offset + i] : mac[offset] & 127), 0)
    return String(number % 1000000).padStart(6, "0")
}
;({code})
