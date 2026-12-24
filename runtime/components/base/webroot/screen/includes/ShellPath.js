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

// The paths under /qapps, whose shell answers for every screen: qapps.xml and the menuData transition of webroot.xml read
// them here.

// a file's extension at the end of a path, or where a cache may take its end to be: before a path parameter (none.css;x)
// or a decoded ?, # or control character (none.css%3Fx)
const FILE_NAME = /\.[a-z][a-z0-9]{1,11}[\/\s]*([;?#\x00-\x1f]|$)/i

// Whether the names after /qapps, as the server reads them (decoded, with no empty one), name a file that no app has: the
// shell's page or the user's menu at such a path is what a browser or a cache would take for the file (OWASP ASVS 14.2.5).
// A screen that takes extra path (a wiki page, a file of a repository) is one the path finds, so it stays.
function isMissingFile(sri, names) {
    if (!FILE_NAME.test(names.join('/'))) return false
    try {
        const target = sri.buildUrl('/apps/' + names.map((name) => encodeURIComponent(name)).join('/'))
        return !target.isTransition() && !target.isScreenUrl()
    } catch (err) {
        return false
    }
}

;({ isMissingFile: isMissingFile })
