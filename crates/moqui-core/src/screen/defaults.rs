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

//! Which answers of the form defaults Big-Reviews1 4.3 changes are in force where this crate renders
//! ([`moqui_lib::form_defaults`]): its constant, which the macro generator passes to ScreenSupport.js as
//! `options.formDefaultsV2`, and which the options and server-static readers here take. A test of this crate may ask for
//! the other answers on its thread ([`with_v2`]), so one fixture renders under both.

/// The new answers of [`moqui_lib::form_defaults`] are in force.
#[cfg(not(test))]
pub(crate) fn v2() -> bool {
    moqui_lib::form_defaults::FORM_DEFAULTS_V2
}

#[cfg(test)]
thread_local! {
    static ASKED: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// The new answers of [`moqui_lib::form_defaults`] are in force: on a test's thread those it asked for.
#[cfg(test)]
pub(crate) fn v2() -> bool {
    ASKED
        .with(std::cell::Cell::get)
        .unwrap_or(moqui_lib::form_defaults::FORM_DEFAULTS_V2)
}

/// `body` with the answers `v2` in force on this thread. What a render generates is kept with its screen's definition,
/// so a test renders each answer on a factory of its own.
#[cfg(test)]
pub(crate) fn with_v2<R>(v2: bool, body: impl FnOnce() -> R) -> R {
    struct Restore(Option<bool>);
    impl Drop for Restore {
        fn drop(&mut self) {
            ASKED.with(|asked| asked.set(self.0));
        }
    }
    let _restore = Restore(ASKED.with(|asked| asked.replace(Some(v2))));
    body()
}
