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

use super::MessageFacade;

#[test]
fn nested_error_scopes_restore_validation_errors_without_losing_messages() {
    let mut facade = MessageFacade::new();
    facade.add_validation_error("form", "field", "svc", "caller");
    facade.add_message("before");
    facade.push_errors();
    assert!(facade.errors().is_empty());
    facade.add_error("outer");
    facade.push_errors();
    facade.add_validation_error("", "tool", "", "inner");
    facade.clear_errors();
    facade.add_message("during");
    facade.pop_errors();
    assert_eq!(facade.errors(), ["outer"]);
    assert!(facade.validation_errors().is_empty());
    facade.pop_errors();
    assert_eq!(facade.errors(), ["outer", "caller"]);
    assert_eq!(facade.validation_errors()[0].field, "field");
    assert_eq!(facade.messages(), ["before", "during"]);
    facade.pop_errors();
    assert_eq!(facade.errors(), ["outer", "caller"]);
}

/// Java's `getErrorsString`: the errors, then each validation error by `toStringPretty`, once.
#[test]
fn the_errors_string_writes_validation_errors_as_java_does() {
    let mut facade = MessageFacade::new();
    facade.add_error("plain");
    facade.add_validation_error(
        "",
        "emailAddress",
        "org.moqui.impl.UserServices.update#UserAccount",
        "Bad",
    );
    facade.add_validation_error("EditThing", "title", "", "Needs a letter");
    facade.add_validation_error("", "", "", "No field");
    assert_eq!(
        facade.errors_text(),
        [
            "plain",
            &format!(
                "Bad(for field Email Address of service {}",
                moqui_lib::string::camel_case_to_pretty("org.moqui.impl.UserServices.update#UserAccount")
            ),
            "Needs a letter(for field Title on form Edit Thing",
            "No field(",
        ]
    );
    assert_eq!(facade.errors(), ["plain", "Bad", "Needs a letter", "No field"]);
    assert_eq!(facade.errors_string(), facade.errors_text().join("\n"));
}

#[test]
fn take_errors_since_leaves_the_earlier_errors_and_the_messages() {
    let mut facade = MessageFacade::new();
    facade.add_error("before");
    let mark = facade.error_mark();
    facade.add_message("info");
    facade.add_validation_error("", "field", "", "after");
    assert_eq!(facade.take_errors_since(mark), ["after"]);
    assert_eq!(facade.errors(), ["before"]);
    assert!(facade.validation_errors().is_empty());
    assert_eq!(facade.messages(), ["info"]);
    facade.clear_errors();
    assert!(facade.take_errors_since(mark).is_empty());
}

/// A fault (a failed body) is told apart from a refusal (an added error) wherever the errors go: set aside and put back,
/// taken back out, cleared, or taken in from another context (MD5-5).
#[test]
fn a_fault_is_told_apart_from_a_refusal_wherever_the_errors_go() {
    let mut facade = MessageFacade::new();
    facade.add_error("Chat room R1 not found");
    facade.add_validation_error("", "body", "", "Enter a message");
    assert!(!facade.has_fault());
    let mark = facade.error_mark();
    facade.add_fault("postgres: connection reset");
    assert!(facade.has_fault());
    assert_eq!(facade.errors().len(), 3);
    facade.push_errors();
    assert!(!facade.has_fault(), "set aside");
    facade.add_error("probe refused");
    facade.clear_errors();
    facade.pop_errors();
    assert!(facade.has_fault(), "put back");
    assert_eq!(facade.take_errors_since(mark), ["postgres: connection reset"]);
    assert!(!facade.has_fault());
    let mut other = MessageFacade::new();
    other.add_fault("timed out");
    facade.absorb(other);
    assert!(facade.has_fault());
    facade.clear_errors();
    assert!(!facade.has_fault());
    facade.add_fault("");
    assert!(!facade.has_fault(), "an empty error is not added");
    // the refusals since a mark: errors were added after it, and none is a fault
    let mark = facade.error_mark();
    assert_eq!(facade.refusals_since(mark), None, "nothing added");
    facade.add_error("refused");
    assert_eq!(facade.refusals_since(mark), Some(&["refused".to_string()][..]));
    facade.add_fault("failed");
    assert_eq!(facade.refusals_since(mark), None);
}

/// A caught error is recorded by its kind: a client kind is a refusal, anything else a fault (MD5-5).
#[test]
fn a_caught_error_is_recorded_by_its_kind() {
    use crate::context::{Error, ErrorKind};
    let mut facade = MessageFacade::new();
    facade.add_caught(&Error::of_kind(ErrorKind::Conflict, "Changed by another user"));
    assert!(!facade.has_fault());
    let wrapped: moqui_lib::error::Error = Error::of_kind(ErrorKind::NotFound, "No such thing").into();
    facade.add_caught(&wrapped);
    assert!(!facade.has_fault(), "the kind is found in the chain");
    facade.add_caught(&moqui_lib::error::Error::new("postgres: connection reset"));
    assert!(facade.has_fault());
    facade.clear_errors();
    facade.add_failure("transaction is rollback-only", ErrorKind::RollbackOnly);
    assert!(facade.has_fault(), "rollback-only alone is not a refusal");
    // a sign-in or an authorization refusal keeps its class, never a fault
    facade.clear_errors();
    facade.add_caught(&Error::of_kind(ErrorKind::Unauthorized, "Not allowed"));
    facade.add_failure("Sign in first", ErrorKind::AuthenticationRequired);
    assert!(!facade.has_fault());
    assert!(facade.has_class(crate::context::ErrorClass::Unauthorized));
    assert!(facade.has_class(crate::context::ErrorClass::AuthenticationRequired));
    let mark = facade.error_mark();
    facade.add_error("refused");
    assert_eq!(facade.kind_since(mark), Some(ErrorKind::Conflict));
    facade.add_failure("Sign in first", ErrorKind::AuthenticationRequired);
    assert_eq!(facade.kind_since(mark), Some(ErrorKind::AuthenticationRequired));
    facade.add_fault("failed");
    assert_eq!(facade.kind_since(mark), Some(ErrorKind::General));
}
