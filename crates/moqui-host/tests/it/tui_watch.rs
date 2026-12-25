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
//! Entity Watch in the terminal client against a served runtime (docs/logic/Entity-Watch.md, "The terminal"): one session in
//! the server's process, as over SSH, and one over HTTP, on the same record. Each is told who else is there and when the other
//! saves, they fill in its form together, and what a session watched ends with it. The session itself is tested in `moqui-tui/tests/watch.rs`.

#![cfg(all(unix, feature = "embedded-postgres", feature = "axum", feature = "tui"))]

use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use moqui_core::context::ExecutionContextFactory;
use moqui_host::tui::HostLink;
use moqui_host::tui_remote::HttpLink;
use moqui_lib::object::{to_plain_string, Value};
use moqui_tui::{walk, Key, KeyPress, Node, Push, ScreenLink, Session, Subscription};

const SCREEN_PATH: &str = "/apps/tuiwatch?emailMessageId=TW_1";
const WAIT: Duration = Duration::from_secs(30);

const DATA: &str = r#"<entity-facade-xml type="seed">
    <moqui.security.UserAccount userId="TW_ANA" username="tw.ana" userFullName="Ana Watch"/>
    <moqui.security.UserGroupMember userGroupId="ADMIN" userId="TW_ANA" fromDate="0"/>
    <moqui.security.ArtifactGroup artifactGroupId="TW_SCREEN" description="Terminal watch"/>
    <moqui.security.ArtifactGroupMember artifactGroupId="TW_SCREEN" artifactName="component://tuiwatch/screen/TuiWatch.xml"
        artifactTypeEnumId="AT_XML_SCREEN" inheritAuthz="Y"/>
    <moqui.security.ArtifactGroupMember artifactGroupId="TW_SCREEN" artifactName="component://tuiwatch/screen/TuiWatchText.xml"
        artifactTypeEnumId="AT_XML_SCREEN" inheritAuthz="Y"/>
    <moqui.security.ArtifactAuthz artifactAuthzId="TW_SCREEN" userGroupId="ADMIN" artifactGroupId="TW_SCREEN"
        authzTypeEnumId="AUTHZT_ALWAYS" authzActionEnumId="AUTHZA_ALL"/>
    <moqui.basic.email.EmailMessage emailMessageId="TW_1" subject="First" body="Text"/>
</entity-facade-xml>"#;

const CONF: &str = r#"<screen-facade>
    <screen location="component://webroot/screen/webroot/apps.xml">
        <subscreens-item name="tuiwatch" menu-title="Terminal Watch" location="component://tuiwatch/screen/TuiWatch.xml"/>
        <subscreens-item name="TuiWatchText" menu-include="false" location="component://tuiwatch/screen/TuiWatchText.xml"/>
    </screen>
</screen-facade>"#;

const SCREEN: &str = r#"<screen require-authentication="true" default-menu-title="Terminal Watch">
    <parameter name="emailMessageId"/>
    <transition name="update"><service-call name="update#moqui.basic.email.EmailMessage"/><default-response url="."/></transition>
    <transition name="text" method="get"><default-response url="../TuiWatchText"><parameter name="emailMessageId"/></default-response></transition>
    <actions><entity-find-one entity-name="moqui.basic.email.EmailMessage" value-field="message"/></actions>
    <widgets>
        <context record-entity="moqui.basic.email.EmailMessage" record-id="${emailMessageId}" title="${message.subject}"/>
        <dynamic-container id="Text" transition="text" parameter-map="{emailMessageId:emailMessageId}"/>
        <form-single name="Message" transition="update" map="message">
            <field name="emailMessageId"><default-field><hidden/></default-field></field>
            <field name="subject"><default-field><text-line/></default-field></field>
            <field name="body"><default-field><text-area/></default-field></field>
            <field name="submitButton"><default-field title="Save"><submit/></default-field></field>
        </form-single>
    </widgets>
</screen>"#;

/// A body with a text that others write.
const TEXT_SCREEN: &str = r#"<screen require-authentication="true" default-menu-include="false">
    <parameter name="emailMessageId"/>
    <actions><entity-find-one entity-name="moqui.basic.email.EmailMessage" value-field="message"/></actions>
    <widgets><markdown-view text="Now: ${message.subject}" live="true"/></widgets>
</screen>"#;

/// A terminal as its loop drives it.
struct Terminal {
    session: Session,
    link: Arc<dyn ScreenLink>,
    pushes: mpsc::Receiver<Push>,
    channel: Subscription,
}

impl Terminal {
    fn open(link: Arc<dyn ScreenLink>) -> Self {
        let (tx, pushes) = mpsc::channel();
        let channel = link
            .subscribe(Arc::new(move |push| {
                let _ = tx.send(push);
            }))
            .expect("the link pushes");
        let mut session = Session::start(SCREEN_PATH);
        session.set_pushed(true);
        session.set_frames(channel.takes_frames());
        let mut terminal = Self {
            session,
            link,
            pushes,
            channel,
        };
        terminal.turn();
        assert_eq!(terminal.subject(), "First", "{}", terminal.session.message());
        terminal
    }

    fn turn(&mut self) {
        while let Ok(push) = self.pushes.try_recv() {
            self.session.on_push(&push);
        }
        self.session.on_time(Instant::now());
        self.session.run_now(&self.link);
        for frame in self.session.take_frames() {
            self.channel.frame(frame);
        }
    }

    fn press(&mut self, key: Key) {
        self.session.press(&KeyPress::plain(key), &self.link);
        self.turn();
    }

    fn key_of(&self, name: &str) -> String {
        let fields = &self.session.index().fields;
        assert!(
            !fields.is_empty(),
            "no fields at {}: {}",
            self.session.path(),
            self.session.message()
        );
        fields.values().find(|field| field.name == name).unwrap().id.clone()
    }

    fn subject_key(&self) -> String {
        self.key_of("subject")
    }

    /// The text that others write, as it is shown.
    fn followed(&self) -> String {
        let mut shown = String::new();
        for model in self.session.nav().models() {
            walk(&model.c, &mut |node| {
                if let Node::Markdown { text, .. } = node {
                    shown.clone_from(text);
                }
            });
        }
        shown
    }

    fn body(&self) -> String {
        self.session.buffer(&self.key_of("body")).to_string()
    }

    fn subject(&self) -> String {
        self.session.buffer(&self.subject_key()).to_string()
    }

    /// Type `text` after the subject.
    fn write(&mut self, text: &str) {
        let key = self.subject_key();
        assert!(self.session.focus_key(&key));
        for ch in text.chars() {
            self.press(Key::Char(ch));
        }
    }

    /// Edit the form together with the others, or stop.
    fn together(&mut self) {
        self.session.press(&KeyPress::with_alt(Key::Char('e')), &self.link);
        self.turn();
    }

    /// Type `text` after the subject and save it.
    fn save(&mut self, text: &str) {
        self.write(text);
        let button = self
            .session
            .index()
            .fields
            .values()
            .find(|field| field.name == "submitButton");
        let button = button.unwrap().id.clone();
        assert!(self.session.focus_key(&button));
        self.press(Key::Enter);
        assert!(!self.session.message_is_error(), "{}", self.session.message());
    }

    fn changed(&self) -> String {
        self.session
            .changed_notice()
            .map(|notice| notice.text)
            .unwrap_or_default()
    }

    fn people(&self) -> String {
        self.session
            .people_notice()
            .map(|notice| notice.text)
            .unwrap_or_default()
    }
}

fn until(what: &str, both: &mut [&mut Terminal], done: impl Fn(&[&mut Terminal]) -> bool) {
    let deadline = Instant::now() + WAIT;
    while !done(both) {
        let said = both.iter().map(|one| (one.people(), one.changed(), one.followed()));
        let said: Vec<(String, String, String)> = said.collect();
        assert!(Instant::now() < deadline, "not in time: {what}: {said:?}");
        both.iter_mut().for_each(|one| one.turn());
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn stored_subject(factory: &Arc<ExecutionContextFactory>) -> String {
    let context = factory.new_context();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    let find = factory
        .entity()
        .unwrap()
        .find("moqui.basic.email.EmailMessage")
        .unwrap();
    let message = find.eq("emailMessageId", Value::string("TW_1")).one().unwrap().unwrap();
    message.get("subject").map(to_plain_string).unwrap_or_default()
}

#[test]
fn two_terminals_on_one_record_are_told_of_each_other() {
    if !crate::common::own_process() {
        return;
    }
    let files = [
        (
            "components/addon/tuiwatch/component.xml",
            r#"<component name="tuiwatch"/>"#,
        ),
        ("components/addon/tuiwatch/screen/TuiWatch.xml", SCREEN),
        ("components/addon/tuiwatch/screen/TuiWatchText.xml", TEXT_SCREEN),
    ];
    let gate = crate::common::start_with_conf_files("tui-watch", Some(DATA), CONF, &[], &files);
    let factory = gate.server.factory();
    let watches = || factory.entity().unwrap().watches().stats().tabs;

    let remote = HttpLink::connect(&format!("http://{}", gate.server.address()), None).unwrap();
    remote.login("john.doe", "moqui", "").unwrap();
    let mut john = Terminal::open(Arc::new(remote));
    let mut ana = Terminal::open(Arc::new(HostLink::as_user(factory, "tw.ana")));
    until("each sees the other", &mut [&mut john, &mut ana], |both| {
        both[0].people() == "Also here: Ana Watch" && both[1].people() == "Also here: John Doe"
    });

    // one in the server's process saves: the other is told, by name, and reads it with F5
    ana.save(" by Ana");
    until("John is told", &mut [&mut john, &mut ana], |both| {
        !both[0].changed().is_empty()
    });
    until("of Ana", &mut [&mut john, &mut ana], |both| {
        both[0].changed() == "Changed by Ana Watch, F5 reads it"
    });
    assert_eq!(ana.changed(), "", "a save of its own");
    assert_eq!(john.subject(), "First");
    // a text that others write is shown by itself
    until("both see the text", &mut [&mut john, &mut ana], |both| {
        both.iter().all(|one| one.followed() == "Now: First by Ana")
    });
    assert_eq!(john.changed(), "Changed by Ana Watch, F5 reads it");
    john.press(Key::F(5));
    assert_eq!((john.subject().as_str(), john.changed().as_str()), ("First by Ana", ""));

    // and the other way, over HTTP
    john.save(", then John");
    until("Ana is told of John", &mut [&mut john, &mut ana], |both| {
        both[1].changed() == "Changed by John Doe, F5 reads it"
    });
    assert_eq!(john.changed(), "", "a save of its own");
    ana.press(Key::F(5));
    assert_eq!(ana.subject(), "First by Ana, then John");

    // they fill in the form together: each has what the other types, and one saves for both
    john.together();
    until("Ana is told that John would", &mut [&mut john, &mut ana], |both| {
        both[1].people() == "John Doe edits a form here, Alt+E joins"
    });
    ana.together();
    until("both edit it", &mut [&mut john, &mut ana], |both| {
        both[0].people() == "Editing with Ana Watch" && both[1].people() == "Editing with John Doe"
    });
    // in a longer text at once, each at another place: what each typed is kept
    for (one, key, text) in [(&mut john, Key::Home, "John: "), (&mut ana, Key::End, " by Ana")] {
        assert!(one.session.focus_key(&one.key_of("body")));
        one.press(key);
        text.chars().for_each(|ch| one.press(Key::Char(ch)));
    }
    until("both have both texts", &mut [&mut john, &mut ana], |both| {
        both.iter().all(|one| one.body() == "John: Text by Ana")
    });
    ana.write(" and Ana");
    until("John has what Ana typed", &mut [&mut john, &mut ana], |both| {
        both[0].subject() == "First by Ana, then John and Ana"
    });
    john.save(".");
    let key = ana.subject_key();
    until("Ana's form is saved too", &mut [&mut john, &mut ana], |both| {
        both[1].subject() == "First by Ana, then John and Ana." && !both[1].session.is_dirty(&key)
    });
    assert_eq!(
        (john.changed().as_str(), john.subject().as_str()),
        ("", "First by Ana, then John and Ana.")
    );
    assert_eq!(stored_subject(factory), "First by Ana, then John and Ana.");
    john.together();
    ana.together();
    until("both have stopped", &mut [&mut john, &mut ana], |both| {
        both[0].people() == "Also here: Ana Watch" && both[1].people() == "Also here: John Doe"
    });
    assert_eq!(ana.changed(), "", "what was saved for both");

    // to type is told, and to leave
    let key = ana.subject_key();
    ana.session.focus_key(&key);
    ana.press(Key::Char('!'));
    until("John sees that Ana types", &mut [&mut john, &mut ana], |both| {
        both[0].people() == "Also here: Ana Watch (editing)"
    });
    assert_eq!(watches(), 2);
    drop(ana);
    assert_eq!(watches(), 1, "what a session in this process watched ends with it");
    until("John sees that Ana left", &mut [&mut john], |both| {
        both[0].people().is_empty()
    });
}
