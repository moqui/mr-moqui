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

use super::*;
use crate::printing::{Format, Receipt, UNCERTAIN};
use std::cell::Cell;

struct Queue(Cell<usize>);

impl Spooler for Queue {
    fn installed(&self) -> Result<Vec<String>, String> {
        Ok(vec!["Label".into()])
    }

    fn submit(&self, queue: &str, _: &str, _: &Format, _: u8, _: &[u8]) -> Receipt {
        assert_eq!(queue, "Label");
        self.0.set(self.0.get() + 1);
        if self.0.get() == 1 {
            return Err(format!("{UNCERTAIN}Connection lost"));
        }
        Ok(Some("Label-2".into()))
    }
}

#[test]
fn account_settings_survive_restart_and_automatic_submissions_never_repeat() -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!("moqui-desktop-print-{}", std::process::id()));
    let queue = Queue(Cell::new(0));
    let mut state = State::load(&dir, "account-a")?;
    let prefs = json!({"main":null,"label":"Label","automatic":true,"zpl":false,"destination":"desktop"});
    assert!(selection(&prefs, &[]).is_err());
    state.configure(selection(&prefs, &queue.installed()?)?)?;
    assert!(state.set_destination(&json!({"destination":"file:///etc"})).is_err());
    state.set_destination(&json!({"destination":"network:warehouse"}))?;
    let mut state = State::load(&dir, "account-a")?;
    assert_eq!(state.settings()["destination"], "network:warehouse");
    let mut other = State::load(&dir, "account-b")?;
    assert_eq!(other.settings()["automatic"], false);
    assert_eq!(other.settings()["destination"], "");
    let mut job = Request::parse(&json!({"role":"label","format":"pdf","itemId":"shipment-label-7",
        "url":"/apps/marble/Shipment/ShipmentDetail/printFile?shipmentId=123&shipmentPackageLabelId=7","automatic":true}))?;
    let fetch = |_: &str| Ok(b"%PDF-1.4\n%%EOF".to_vec());
    assert!(other.print(&queue, &job, fetch, || Ok(())).is_err());
    assert!(state
        .print(&queue, &job, fetch, || Err("Account changed".into()))
        .is_err());
    assert_eq!(queue.0.get(), 0);
    assert!(state.print(&queue, &job, fetch, || Ok(())).is_err());
    let mut state = State::load(&dir, "account-a")?;
    assert_eq!(state.print(&queue, &job, fetch, || Ok(()))?["status"], "uncertain");
    assert_eq!(queue.0.get(), 1);
    job.automatic = false;
    assert_eq!(state.print(&queue, &job, fetch, || Ok(()))?["status"], "submitted");
    job.automatic = true;
    job.item = "shipment-label-8".into();
    assert_eq!(state.print(&queue, &job, fetch, || Ok(()))?["status"], "submitted");
    let mut state = State::load(&dir, "account-a")?;
    assert_eq!(
        state.print(&queue, &job, fetch, || Ok(()))?,
        json!({"status":"duplicate","jobId":"Label-2"})
    );
    assert_eq!(queue.0.get(), 3);
    std::fs::remove_dir_all(dir).map_err(|e| e.to_string())
}
