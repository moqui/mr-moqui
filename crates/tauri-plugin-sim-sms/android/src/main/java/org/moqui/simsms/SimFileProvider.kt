// This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.

package org.moqui.simsms

import androidx.core.content.FileProvider

/**
 * The library's own FileProvider (`${applicationId}.simsms`, not exported): the MMS PDUs the phone process reads for a
 * send and writes for a fetch, in the cache's `sim-sms/` ([SimSms.mmsDir]). A class of its own, so it never merges with
 * a FileProvider of the app's.
 */
class SimFileProvider : FileProvider()
