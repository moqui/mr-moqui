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

const SKILL: &str = "moqui.agent.AgentSkill";

fn agents_run(installed: &Held, skills: &[&str], lessons: &[&str]) -> (File, Journal, Sink) {
    let mut probe = MemorySource::new(agents::mappings().into_iter().map(|m| (m.table, vec![])).collect());
    let (set, mut mapper) = frozen("java-agents", "agents", agents::prepare(&mut probe, installed).unwrap());
    let tables: Vec<_> = set
        .mappings
        .iter()
        .map(|m| {
            let texts = if m.name == "llm_skill" { skills } else { lessons };
            (
                m.table.clone(),
                texts.iter().map(|text| named(&m.table, text)).collect(),
            )
        })
        .collect();
    let mut source = MemorySource::new(tables);
    let file = File::new();
    let mut j = file.open(&set, "agents", true);
    let mut sink = Sink::default();
    run(&set, &mut source, &mut j, &mut mapper, &mut sink, 2, |_| Ok(())).unwrap();
    (file, j, sink)
}

fn site_skill(id: &str, name: &str, body: &str) -> (&'static str, ValueMap) {
    let fields = shared::table("t", "skillId", "skillName body");
    (
        SKILL,
        named(&fields, &format!("skillId={id} skillName={name} body={body}")),
    )
}

#[test]
fn a_java_without_the_agent_tools_has_nothing_to_import() {
    let nothing = Held(vec![]);
    let (mappings, _) = agents::prepare(&mut MemorySource::new(vec![]), &nothing).unwrap();
    assert!(mappings.is_empty());
}

#[test]
fn a_skill_a_person_wrote_becomes_an_agent_skill_and_a_file_backed_one_is_its_components() {
    let installed = Held(vec![
        site_skill("MR_SAME", "same-file", "Steps"),
        site_skill("MR_OTHER", "changed-file", "Newer"),
        site_skill("MR_TAKEN", "taken", "Other"),
    ]);
    let skills = [
        "skill_id=A1 name=authored title=Authored summary=Short body=Do status_id=LsksActive provenance_id=LskpHuman risk_id=LskConfirm kind=reference version=3 world_success_count=4",
        "skill_id=A2 name=proposed body=Try status_id=LsksProposed provenance_id=LskpSim",
        "skill_id=A3 name=odd body=X status_id=LsksUnknown",
        "skill_id=A4 name=taken body=Mine status_id=LsksActive",
        "skill_id=F1 name=same-file body=Steps source_location=component://C/skill/a.md status_id=LsksActive",
        "skill_id=F2 name=changed-file body=Older source_location=component://C/skill/b.md",
        "skill_id=F3 name=gone-file body=Gone source_location=component://C/skill/c.md",
    ];
    let lessons = [
        "lesson_id=L1 skill_id=A1 title=Remember body=Check_first status_id=LsksActive",
        "lesson_id=L2 skill_id=F3 body=Only_body",
        "lesson_id=L3 skill_id=A3 body=Waits",
        "lesson_id=L4 skill_id=F1 body=Taken status_id=LsksRejected",
    ];
    let (_file, j, sink) = agents_run(&installed, &skills, &lessons);
    let row = |id: &str| sink.rows[&encode(&[Value::string(id)]).unwrap()].clone();
    let a1 = row("A1");
    assert_eq!(a1["skillName"].as_str(), Some("authored"));
    assert_eq!(a1["statusId"].as_str(), Some("AgskPublished"));
    assert_eq!(a1["provenance"].as_str(), Some("admin"));
    assert_eq!(a1["description"].as_str(), Some("Short"));
    assert_eq!(a1["skillKind"].as_str(), Some("reference"));
    assert_eq!(a1["frontMatterJson"].as_str(), Some(r#"{"risk":"confirm"}"#));
    assert_eq!(a1["successCount"].as_str(), Some("4"));
    let a2 = row("A2");
    assert_eq!(a2["statusId"].as_str(), Some("AgskDraft"));
    // only a person's skill may lower a risk
    assert_eq!(a2["provenance"].as_str(), Some("learned"));
    assert!(a2["frontMatterJson"].is_null());
    assert_eq!(reason(&j, "llm_skill", &["A3"]), "skill-status-unmapped");
    assert_eq!(reason(&j, "llm_skill", &["A4"]), "skill-name-in-target");
    // a file the target has with the same body is that skill
    assert_eq!(reason(&j, "llm_skill", &["F1"]), "written");
    assert_eq!(
        j.resolve("llm_skill", &[Value::string("F1")]).unwrap().unwrap(),
        [Value::string("MR_SAME")]
    );
    assert_eq!(reason(&j, "llm_skill", &["F2"]), "skill-file-in-target");
    assert_eq!(reason(&j, "llm_skill", &["F3"]), "skill-source-file");
    let l1 = row("L1");
    assert_eq!(l1["lessonText"].as_str(), Some("Remember\n\nCheck_first"));
    assert_eq!(l1["statusId"].as_str(), Some("AglApproved"));
    assert_eq!(l1["skillId"].as_str(), Some("A1"));
    assert_eq!(l1["skillName"].as_str(), Some("authored"));
    // a lesson of a component's skill is anchored by its name
    let l2 = row("L2");
    assert!(l2["skillId"].is_null());
    assert_eq!(l2["skillName"].as_str(), Some("gone-file"));
    assert_eq!(l2["statusId"].as_str(), Some("AglProposed"));
    // a lesson of a skill held for review waits for it
    assert!(reason(&j, "llm_lesson", &["L3"]).starts_with(r#"["llm_skill""#));
    let l4 = row("L4");
    assert_eq!(l4["skillId"].as_str(), Some("MR_SAME"));
    assert_eq!(l4["statusId"].as_str(), Some("AglRejected"));
    // the skills of the files, and the waiting lesson, are not written
    assert_eq!(sink.rows.len(), 5);
}
