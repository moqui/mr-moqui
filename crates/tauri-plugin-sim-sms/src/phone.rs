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

//! What the crate asks of its Kotlin ([`Phone`]): Android's Telephony provider (the store, as the default SMS app),
//! `SmsManager`, the role, the SIMs, the notifications and WorkManager. On Android it is the JNI calls of
//! `android.rs` (`org.moqui.simsms.SimSms`); the host tests have a fake. The rows pass as JSON, in these shapes.

use serde::{Deserialize, Serialize};

use crate::state::{Line, PartRef};

/// An address of a message or a thread: as the provider has it, and Android's E.164 of it with the SIM's country
/// (`PhoneNumberUtils.formatNumberToE164`; none when it is no number there).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Addr {
    pub raw: String,
    pub e164: Option<String>,
}

impl Addr {
    /// Its key ([`crate::keys::person_key`]).
    #[must_use]
    pub fn key(&self) -> Option<String> {
        crate::keys::person_key(&self.raw, self.e164.as_deref())
    }
}

/// A message of the provider: an SMS (`Sms`, its parts joined) or an MMS (`Mms` with its `addr` and `part` rows).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Row {
    /// `sms` or `mms`.
    pub kind: String,
    pub id: i64,
    /// Milliseconds since 1970 (an MMS's seconds times 1000).
    pub date: i64,
    pub thread_id: i64,
    pub sub_id: Option<i64>,
    /// Sent from the phone (the sent, outbox and failed boxes).
    pub outgoing: bool,
    /// `received`, `sending`, `sent`, `delivered` or `failed`; a received MMS not fetched yet: `downloading`,
    /// `notDownloaded` (held on mobile data, with Download) or `downloadFailed` (with Retry).
    pub status: String,
    /// Who sent a received one.
    pub sender: Option<Addr>,
    pub text: String,
    /// An MMS's parts (its text's too, which `text` has joined).
    pub parts: Vec<PartRef>,
    pub read: bool,
    /// The thread's people (the provider's `recipient_ids`), so the row's room is known.
    pub recipients: Vec<Addr>,
}

impl Row {
    /// Its event id for the server: `s:<_id>:<date>` or `m:<_id>:<date>` (an id the provider reuses after a delete is
    /// another message).
    #[must_use]
    pub fn event_id(&self) -> String {
        let kind = if self.kind == "mms" { "m" } else { "s" };
        format!("{kind}:{}:{}", self.id, self.date.max(0))
    }

    /// Its id in a thread's page (`s:<_id>`, `m:<_id>`).
    #[must_use]
    pub fn page_id(&self) -> String {
        let kind = if self.kind == "mms" { "m" } else { "s" };
        format!("{kind}:{}", self.id)
    }
}

/// A thread of the provider (`content://mms-sms/conversations`), with its people.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ThreadInfo {
    pub thread_id: i64,
    pub recipients: Vec<Addr>,
    pub snippet: String,
    pub date: i64,
    pub unread_count: i64,
    pub sub_id: Option<i64>,
    pub outgoing: bool,
}

/// A page of a thread's rows for the import: oldest first, after the cursor.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ImportPage {
    pub recipients: Vec<Addr>,
    pub rows: Vec<Row>,
    /// No row of the thread after these.
    pub done: bool,
}

/// What the carrier allows an MMS (`SmsManager.getCarrierConfigValues`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MmsConfig {
    /// `MMS_CONFIG_MAX_MESSAGE_SIZE`, bytes.
    pub max_message_size: i64,
    /// `MMS_CONFIG_RECIPIENT_LIMIT`; 0 or less is no limit.
    pub recipient_limit: i64,
    /// `MMS_CONFIG_SMS_TO_MMS_TEXT_THRESHOLD`: a text of more SMS parts goes as an MMS; 0 or less never.
    pub sms_to_mms_text_threshold: i64,
    /// Whether the MMSC is told a notification was fetched (`MMS_CONFIG_NOTIFY_WAP_MMSC_ENABLED`).
    pub notify_wap_mmsc: bool,
}

impl Default for MmsConfig {
    fn default() -> Self {
        Self {
            max_message_size: 300 * 1024,
            recipient_limit: 20,
            sms_to_mms_text_threshold: -1,
            notify_wap_mmsc: true,
        }
    }
}

/// A text to send by SMS (`sendMultipartTextMessage`, a sent and a delivery intent per part, each with the tag).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TextSend {
    pub tag: String,
    pub sub_id: Option<i64>,
    pub number: String,
    pub text: String,
}

/// A part of an MMS to write to the provider with its send: its bytes in a file of the crate's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OutPart {
    pub content_type: String,
    pub name: String,
    pub file: String,
}

/// An MMS to send (`sendMultimediaMessage` with the PDU's file through the FileProvider, and its sent intent with the
/// tag), written to the provider as its parts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MmsSend {
    pub tag: String,
    pub sub_id: Option<i64>,
    pub numbers: Vec<String>,
    pub text: String,
    /// The m-send-req's file.
    pub pdu_file: String,
    pub parts: Vec<OutPart>,
    pub transaction_id: String,
}

/// A send Android took: the provider row written for it (its outbox), and how many parts it answers.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Started {
    /// `sms` or `mms`: the provider table of its row.
    pub kind: String,
    pub row_id: i64,
    pub date: i64,
    pub thread_id: i64,
    pub parts: u32,
    /// Android refused it at once: why (`noService`, `radioOff`, a result code), with no row's answer to wait for.
    pub error: Option<String>,
}

/// What the crate asks of its Kotlin. Every call may make the provider or Android work, so none on the main thread.
pub trait Phone: Send + Sync {
    /// Whether the app holds the SMS role (`RoleManager.isRoleHeld(ROLE_SMS)`, else `getDefaultSmsPackage`).
    fn role_held(&self) -> bool;
    /// Start the role's question: the RCS warning first (the crate's activity), then Android's dialog; the answer comes
    /// by `SimSmsNative.roleAnswered`.
    ///
    /// # Errors
    ///
    /// The activity did not start.
    fn role_request(&self) -> Result<(), String>;
    /// Android's default apps settings (`Settings.ACTION_MANAGE_DEFAULT_APPS_SETTINGS`), where the user gives a role to
    /// another app: no app can give a role back by itself.
    ///
    /// # Errors
    ///
    /// The settings did not open.
    fn role_settings(&self) -> Result<(), String>;
    /// Whether the default APK (the manifest's `org.moqui.simsms.DEFAULT_APP_ID`, from `MOQUI_ANDROID_DEFAULT_APP_ID`) is
    /// installed beside this phone APK, so its notifications would come twice.
    fn other_app_installed(&self) -> bool;
    /// The SIMs (`SubscriptionManager.getActiveSubscriptionInfoList`), each with its own number.
    fn lines(&self) -> Vec<Line>;
    /// A number as typed, in E.164 with the country of SIM `sub_id` (`PhoneNumberUtils.formatNumberToE164`); none when
    /// it is no number there.
    fn e164(&self, number: &str, sub_id: Option<i64>) -> Option<String>;
    /// The phone's name (`Settings.Global.DEVICE_NAME`, else the model).
    fn phone_name(&self) -> String;
    /// The threads by their last message, before `before` (ms), at most `limit`.
    ///
    /// # Errors
    ///
    /// The provider did not answer.
    fn threads(&self, before: Option<i64>, limit: usize) -> Result<Vec<ThreadInfo>, String>;
    /// A thread's messages before `before` (ms), the newest `limit` of them, oldest first.
    ///
    /// # Errors
    ///
    /// The provider did not answer.
    fn messages(&self, thread_id: i64, before: Option<i64>, limit: usize) -> Result<Vec<Row>, String>;
    /// Every thread's id, by its last message (the newest first), for the import.
    ///
    /// # Errors
    ///
    /// The provider did not answer.
    fn import_threads(&self) -> Result<Vec<i64>, String>;
    /// The next rows of a thread for the import, oldest first, after `after` (by date, kind and id).
    ///
    /// # Errors
    ///
    /// The provider did not answer.
    fn import_rows(
        &self,
        thread_id: i64,
        after: Option<&crate::state::Cursor>,
        limit: usize,
    ) -> Result<ImportPage, String>;
    /// The bytes of an MMS part (`content://mms/part/<id>`); none when it is gone or too large.
    fn part_bytes(&self, part_id: i64) -> Option<Vec<u8>>;
    /// A picture made to fit `max_bytes` (scaled, as a JPEG); none when it is no picture Android reads.
    fn scale_picture(&self, bytes: &[u8], max_bytes: usize) -> Option<Vec<u8>>;
    /// What the carrier of SIM `sub_id` (else the default) allows an MMS.
    fn mms_config(&self, sub_id: Option<i64>) -> MmsConfig;
    /// Send a text by SMS, its row written to the provider's outbox first.
    ///
    /// # Errors
    ///
    /// The native code failed.
    fn send_text(&self, send: &TextSend) -> Result<Started, String>;
    /// Send an MMS, its row and parts written to the provider's outbox first.
    ///
    /// # Errors
    ///
    /// The native code failed.
    fn send_mms(&self, send: &MmsSend) -> Result<Started, String>;
    /// The thread of these numbers (`Telephony.Threads.getOrCreateThreadId`).
    fn thread_of(&self, numbers: &[String]) -> Option<i64>;
    /// A thread read and seen in the provider, and its notification cancelled.
    ///
    /// # Errors
    ///
    /// The provider did not answer.
    fn mark_read(&self, thread_id: i64) -> Result<(), String>;
    /// A received MMS not fetched (its notification's row, `row_id`, of thread `thread_id`) fetched now, by hand (Retry,
    /// Download): `downloadMultimediaMessage` again, then the MMSC told with an m-acknowledge-ind.
    ///
    /// # Errors
    ///
    /// No such row waiting in that thread, or the native code failed.
    fn download(&self, row_id: i64, thread_id: i64) -> Result<(), String>;
    /// A thread's rows dated up to `until` (epoch ms) read and seen in the provider, and its notification cancelled when
    /// none of its rows is unread then: how many are unread still.
    ///
    /// # Errors
    ///
    /// The provider did not answer.
    fn mark_read_until(&self, thread_id: i64, until: i64) -> Result<i64, String>;
    /// A thread deleted from the provider (and its notification).
    ///
    /// # Errors
    ///
    /// The provider did not answer.
    fn delete_thread(&self, thread_id: i64) -> Result<(), String>;
    /// Schedule the take: now and expedited (a push), and every 15 minutes while `periodic` (the sync on), or not.
    fn schedule(&self, expedited: bool, periodic: bool);
}
