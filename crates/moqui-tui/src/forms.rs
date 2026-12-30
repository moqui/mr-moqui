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

//! The fields, forms, lists, links and dialogs of the levels on screen, found once per model change, with what a form
//! posts and the checks it makes before a submit (plans/archive/Screen-TUI-Impl.md 1.7, 2.3).
//!
//! A field's value is in the edit buffers under its id. A find field has parts, under `id#part`: a date or range find
//! `#from` and `#thru`, a text find `#op`, `#not` and `#ic`, a drop-down with `show-not` `#not`.

use std::collections::BTreeMap;

use crate::model::{walk, Choice, FormList, Node, Rule, ScreenModel, VisibleWhen, Widget};

/// Which overlay a focusable item belongs to. A dialog, the find dialog of a list, or the editor of a list's row keeps
/// focus inside it.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Scope {
    #[default]
    Main,
    Dialog(String),
    Find(String),
    /// The fields of row `n` of a list, in the row editor.
    Row(String, usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FocusKind {
    /// A text input: text line, text area, password, date, a find part.
    Text,
    DropDown,
    Check,
    Radio,
    Button,
    Link,
    List,
    /// The button that opens a dialog: a container-dialog, a dynamic-dialog, a row action.
    Dialog,
    /// A button-menu: Enter opens its items.
    Menu,
    Tree,
    /// The title of a collapsible box: Enter opens or closes it.
    Toggle,
    /// A click-to-edit value: Enter opens its editor.
    Edit,
    Component,
}

/// One item of the focus order, which is the reading order of the screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FocusItem {
    /// The node id, or `field id#part` for a part of a find field.
    pub key: String,
    /// The node the item is drawn in: the field of a part.
    pub node: String,
    pub kind: FocusKind,
    pub scope: Scope,
    /// The collapsible boxes around it: while one is closed the item is not in the focus order.
    pub boxes: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FieldInfo {
    pub id: String,
    pub name: String,
    pub title: String,
    /// The form the field posts with, or a list whose header (find) field it is.
    pub form: Option<String>,
    pub list: Option<String>,
    pub required: bool,
    pub maxlength: u32,
    pub rules: Vec<Rule>,
    pub tooltip: String,
    pub visible_when: Option<VisibleWhen>,
    pub require_when: Option<VisibleWhen>,
    pub widget: Widget,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormInfo {
    pub exclude_empty_fields: bool,
    pub id: String,
    pub name: String,
    pub transition_url: String,
    pub method: String,
    pub hidden: Vec<(String, String)>,
    pub submit_message: String,
    /// The screen stays as it is after a good submit that answers with it, or with nothing.
    pub background_submit: bool,
    pub background_reload_id: String,
    pub background_hide_id: String,
    /// Field ids in document order.
    pub fields: Vec<String>,
    /// The form of a row action: it posts the selected rows of this list too.
    pub selection: Option<String>,
    pub multipart: bool,
    /// Its id in a qvt render of the same screen ([`Node::Form`]'s `dom_id`; a list row's `<list>_<row>`).
    pub dom_id: String,
    /// Its transition is not read-only.
    pub writes: bool,
    /// The field id of its `focus-field`, empty for none: where the cursor goes when its submit answers with this
    /// screen.
    pub focus_field: String,
    /// What it is known by to those who may fill it in together ([`Node::Form`]'s `co_edit`); empty when it is not shared.
    pub co_edit: String,
    /// A list's row: a data row's form, or a first, second or last row with its own transition (the form node's `kind`
    /// `row`, an entry list's add row), where a word typed would press a screen key's letter.
    pub list_row: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LinkInfo {
    pub id: String,
    pub text: String,
    pub url: String,
    pub kind: String,
    pub method: String,
    pub confirm: String,
    pub disabled: bool,
    /// Why it is disabled, when its author says: the message when it is followed.
    pub reason: String,
    /// It runs a transition that is not read-only.
    pub writes: bool,
    /// An authored browser target, independent of the URL's route or content type.
    pub browser: bool,
}

impl LinkInfo {
    /// A plain link to follow: no kind, method, confirmation or browser target.
    fn to(id: &str, text: &str, url: &str) -> Self {
        LinkInfo {
            id: id.to_string(),
            text: text.to_string(),
            url: url.to_string(),
            ..Default::default()
        }
    }

    /// The link a `Node::Link` is, as authored; `None` for any other node.
    fn of_node(node: &Node) -> Option<Self> {
        let Node::Link {
            id,
            text,
            url,
            browser,
            kind,
            method,
            confirm,
            disabled,
            reason,
            writes,
            ..
        } = node
        else {
            return None;
        };
        Some(LinkInfo {
            id: id.clone(),
            text: text.clone(),
            url: url.clone(),
            kind: kind.clone(),
            method: method.clone(),
            confirm: confirm.clone(),
            disabled: *disabled,
            reason: reason.clone(),
            writes: *writes,
            browser: *browser,
        })
    }

    /// A link that runs a transition rather than opening a screen: a hidden-form link posts, as `m-form-link` does.
    pub fn posts(&self) -> bool {
        self.kind == "hidden-form" || self.kind == "hidden-form-link" || self.method.eq_ignore_ascii_case("post")
    }
}

/// The key of a screen action (`shortcut` on a link, a dialog or a submit button; docs/ui/TUI.md, Keys): what it
/// presses, and where it acts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shortcut {
    pub key: char,
    /// The link, dialog or submit field it presses.
    pub target: String,
    /// [`FocusKind::Link`], [`FocusKind::Dialog`] or [`FocusKind::Button`].
    pub kind: FocusKind,
    /// What the key line and F10 call it.
    pub label: String,
    /// It acts while this scope is the current one: the screen, or the dialog it is in.
    pub scope: Scope,
    /// The button menu whose item it is: it acts while that menu is open, and on F10.
    pub menu: Option<String>,
}

/// A subscreen tab, for Alt+1 to Alt+9.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TabInfo {
    pub title: String,
    pub url: String,
    pub active: bool,
}

/// A dynamic dialog or container: what its body loads from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DynamicInfo {
    pub url: String,
    /// A dialog opens on Enter; a container loads with the screen.
    pub dialog: bool,
}

/// A button-menu: its text and its items' link ids.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuInfo {
    pub text: String,
    pub links: Vec<String>,
    /// The dialogs among its items (a container-dialog or dynamic-dialog in the button-menu): id and label.
    pub dialogs: Vec<(String, String)>,
}

/// The items of a button-menu: its children, and in place of a section or another container the ones it holds. A dialog is
/// one item, whatever its body holds.
fn menu_items(nodes: &[Node]) -> Vec<&Node> {
    nodes
        .iter()
        .flat_map(|node| match node {
            Node::Dialog { .. } | Node::DynamicDialog { .. } => vec![node],
            _ if node.children().is_empty() => vec![node],
            _ => menu_items(node.children()),
        })
        .collect()
}

/// A tree: where its nodes load from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeInfo {
    pub url: String,
    pub open_path: String,
    pub parameters: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ComponentInfo {
    pub name: String,
    pub props: serde_json::Value,
    /// The screen path its transitions are under.
    pub base: String,
}

/// A wizard's steps: Back and Next are its links `#back` and `#next`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WizardInfo {
    pub id: String,
    pub steps: Vec<TabInfo>,
    pub active: usize,
}

/// The fields of a list row, and the form they post with: the row's own, or the multi form of the list. With no form,
/// the row's click-to-edit values in a list that posts nowhere: each posts itself to its own transition.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowInfo {
    pub form: Option<String>,
    pub fields: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Index {
    pub fields: BTreeMap<String, FieldInfo>,
    pub forms: BTreeMap<String, FormInfo>,
    pub lists: BTreeMap<String, FormList>,
    pub links: BTreeMap<String, LinkInfo>,
    /// Link ids in reading order, row links included: link `[n]` of `#` numbering is `link_order[n - 1]`.
    pub link_order: Vec<String>,
    /// Dialog id to title.
    pub dialogs: BTreeMap<String, String>,
    /// A row action's dialog id to its list.
    pub dialog_lists: BTreeMap<String, String>,
    /// A dialog that stays open after a save (`keep-open`): its id to the names of the fields that keep their values.
    pub keep_open: BTreeMap<String, Vec<String>>,
    pub dynamic: BTreeMap<String, DynamicInfo>,
    pub menus: BTreeMap<String, MenuInfo>,
    pub trees: BTreeMap<String, TreeInfo>,
    pub components: BTreeMap<String, ComponentInfo>,
    /// A collapsible box's id to its `initial`.
    pub boxes: BTreeMap<String, String>,
    /// The key of the screen that holds each box (its `memory`), by box id: how the user left it is remembered by it.
    pub box_memory: BTreeMap<String, String>,
    /// The fields of each list row that has some to edit, by list id and row.
    pub rows: BTreeMap<(String, usize), RowInfo>,
    /// The dialogs of each list row, by list id and row.
    pub row_dialogs: BTreeMap<(String, usize), Vec<String>>,
    /// The dialogs a `section-iterate` repeats and the forms outside of them, one for each entry in reading order, by the name
    /// they share ([`repeated`]). Their ids are numbered (`Edit`, `Edit~2`) and say nothing of the entry.
    pub repeats: BTreeMap<String, Vec<String>>,
    /// The same for the links of its entries, also those in the dialogs, and of the rows of a list that are only numbered.
    pub repeated_links: BTreeMap<String, Vec<String>>,
    /// The lists in its entries, by the name they share: one for each, numbered as they are.
    pub repeated_lists: BTreeMap<String, Vec<String>>,
    pub tabs: Vec<TabInfo>,
    /// The screen actions' keys in reading order; the first of a key in a scope is the one it presses.
    pub shortcuts: Vec<Shortcut>,
    pub wizard: Option<WizardInfo>,
    /// Every focusable item in reading order, in every scope.
    pub order: Vec<FocusItem>,
}

/// Where a node is: the scope it is focused in, the form it posts with, the list whose find it is, the list whose rows
/// a row action takes, and the collapsible boxes around it.
#[derive(Clone, Debug, Default)]
struct At {
    scope: Scope,
    form: Option<String>,
    list: Option<String>,
    selection: Option<String>,
    boxes: Vec<String>,
    /// In an entry of a `section-iterate`, or in a dialog of a list's row; `repeated` not in a dialog, which is what is repeated
    /// then.
    repeated: bool,
    in_entry: bool,
}

/// What the numbered ids of a repeated dialog, form or link have in common. The `~` keeps it from being an id of the screen.
pub fn repeated(id: &str) -> String {
    let own = id
        .rsplit_once('~')
        .filter(|(_, number)| number.parse::<usize>().is_ok());
    format!("{}~", own.map_or(id, |(own, _)| own))
}

/// A dialog the session adds that is not in a screen: a quick create, the tray, a document.
#[derive(Clone, Debug, PartialEq)]
pub struct Extra {
    pub id: String,
    pub title: String,
    /// Where its body was read; empty for one the session makes itself.
    pub url: String,
    pub c: Vec<Node>,
}

impl Index {
    /// Index the levels from the outermost to the leaf.
    pub fn of<'a>(levels: impl IntoIterator<Item = &'a ScreenModel>) -> Self {
        Self::with_extras(levels, &[])
    }

    /// The levels, and the dialogs the session holds outside them.
    pub fn with_extras<'a>(levels: impl IntoIterator<Item = &'a ScreenModel>, extras: &[Extra]) -> Self {
        let mut index = Self::default();
        for model in levels {
            index.add(&model.c, &At::default());
        }
        for extra in extras {
            index.dialogs.insert(extra.id.clone(), extra.title.clone());
            let at = At {
                scope: Scope::Dialog(extra.id.clone()),
                ..At::default()
            };
            index.add(&extra.c, &at);
        }
        index
    }

    fn repeat(&mut self, id: &str, at: &At) {
        if at.repeated {
            self.repeats.entry(repeated(id)).or_default().push(id.to_string());
        }
    }

    fn repeat_link(&mut self, id: &str, at: &At) {
        if at.in_entry {
            self.repeated_links
                .entry(repeated(id))
                .or_default()
                .push(id.to_string());
        }
    }

    fn add(&mut self, nodes: &[Node], at: &At) {
        for node in nodes {
            match node {
                Node::Section { iterate: true, c, .. } => {
                    let entry = At {
                        repeated: true,
                        in_entry: true,
                        ..at.clone()
                    };
                    self.add(c, &entry);
                }
                Node::Form {
                    exclude_empty_fields,
                    id,
                    name,
                    kind,
                    multipart,
                    transition_url,
                    method,
                    hidden,
                    submit_message,
                    background_submit,
                    background_reload_id,
                    background_hide_id,
                    dom_id,
                    writes,
                    list,
                    focus_field,
                    co_edit,
                    c,
                } => {
                    self.repeat(id, at);
                    let mut fields = Vec::new();
                    let mut focus = String::new();
                    walk(c, &mut |inner| {
                        if let Node::Field { id, name, .. } = inner {
                            fields.push(id.clone());
                            if focus.is_empty() && !focus_field.is_empty() && name == focus_field {
                                focus = id.clone();
                            }
                        }
                    });
                    self.forms.insert(
                        id.clone(),
                        FormInfo {
                            exclude_empty_fields: *exclude_empty_fields,
                            id: id.clone(),
                            name: name.clone(),
                            transition_url: transition_url.clone(),
                            method: if method.is_empty() {
                                "post".to_string()
                            } else {
                                method.clone()
                            },
                            hidden: hidden
                                .iter()
                                .map(|item| (item.name.clone(), item.value.clone()))
                                .collect(),
                            submit_message: submit_message.clone(),
                            background_submit: *background_submit,
                            background_reload_id: background_reload_id.clone(),
                            background_hide_id: background_hide_id.clone(),
                            fields,
                            selection: if list.is_empty() {
                                at.selection.clone()
                            } else {
                                Some(list.clone())
                            },
                            multipart: *multipart,
                            dom_id: dom_id.clone(),
                            writes: *writes,
                            focus_field: focus,
                            co_edit: co_edit.clone(),
                            list_row: kind == "row",
                        },
                    );
                    let inner = At {
                        form: Some(id.clone()),
                        list: None,
                        ..at.clone()
                    };
                    self.add(c, &inner);
                }
                Node::Field { id, w, .. } => {
                    if at.form.is_none() && matches!(w, Widget::Editable { .. }) {
                        self.repeat(id, at);
                    }
                    self.add_field(node, at);
                }
                Node::Link {
                    id,
                    text,
                    disabled,
                    reason,
                    shortcut,
                    ..
                } => {
                    if let Some(link) = LinkInfo::of_node(node) {
                        self.add_link(link, true);
                        self.repeat_link(id, at);
                    }
                    // a link disabled for a reason takes focus, to say why (section 1.2's hint line); only one the user may
                    // follow has its key
                    if !disabled || !reason.is_empty() {
                        self.push(id, FocusKind::Link, at);
                    }
                    if !disabled {
                        self.add_shortcut(shortcut, id, FocusKind::Link, text, at, None);
                    }
                }
                Node::FormList { list } => self.add_list(list, at),
                Node::Dialog {
                    id,
                    title,
                    button,
                    list,
                    shortcut,
                    keep_open,
                    keep_values,
                    c,
                } => {
                    self.dialogs.insert(id.clone(), title.clone());
                    self.repeat(id, at);
                    self.add_keep_open(id, *keep_open, keep_values);
                    self.push(id, FocusKind::Dialog, at);
                    let label = if button.trim().is_empty() { title } else { button };
                    self.add_shortcut(shortcut, id, FocusKind::Dialog, label, at, None);
                    let mut inner = At {
                        scope: Scope::Dialog(id.clone()),
                        repeated: false,
                        ..at.clone()
                    };
                    if !list.is_empty() {
                        self.dialog_lists.insert(id.clone(), list.clone());
                        inner.selection = Some(list.clone());
                    }
                    self.add(c, &inner);
                }
                Node::DynamicDialog {
                    id,
                    url,
                    button,
                    title,
                    shortcut,
                    keep_open,
                    keep_values,
                    c,
                } => {
                    let shown = if title.is_empty() { button } else { title };
                    self.dialogs.insert(id.clone(), shown.clone());
                    self.add_keep_open(id, *keep_open, keep_values);
                    self.dynamic.insert(
                        id.clone(),
                        DynamicInfo {
                            url: url.clone(),
                            dialog: true,
                        },
                    );
                    self.repeat(id, at);
                    self.push(id, FocusKind::Dialog, at);
                    let label = if button.trim().is_empty() { title } else { button };
                    self.add_shortcut(shortcut, id, FocusKind::Dialog, label, at, None);
                    let inner = At {
                        scope: Scope::Dialog(id.clone()),
                        repeated: false,
                        ..at.clone()
                    };
                    self.add(c, &inner);
                }
                Node::DynamicContainer { id, url, c } => {
                    self.dynamic.insert(
                        id.clone(),
                        DynamicInfo {
                            url: url.clone(),
                            dialog: false,
                        },
                    );
                    self.add(c, at);
                }
                Node::ButtonMenu { id, text, c } => {
                    let mut links = Vec::new();
                    let mut keys = Vec::new();
                    let items = menu_items(c);
                    // its items may be the entries, of one menu
                    let mut has_entries = false;
                    walk(c, &mut |item| {
                        has_entries |= matches!(item, Node::Section { iterate: true, .. })
                    });
                    let at = &At {
                        repeated: at.repeated || has_entries,
                        in_entry: at.in_entry || has_entries,
                        ..at.clone()
                    };
                    for item in &items {
                        if let Some(link) = LinkInfo::of_node(item) {
                            if let Node::Link { shortcut, .. } = item {
                                if !link.disabled {
                                    keys.push((shortcut.clone(), link.id.clone(), FocusKind::Link, link.text.clone()));
                                }
                            }
                            links.push(link.id.clone());
                            self.repeat_link(&link.id, at);
                            self.add_link(link, false);
                        }
                    }
                    // A dialog among the menu's items opens from the menu: it is indexed (its fields, its body) as a dialog of
                    // the screen, but is not a stop of its own. Its item reads as its button, as in the browser's menu
                    // ("New group of any kind"), its title only when it has no button text. A section or loop among the items
                    // stands for what it writes.
                    let mut dialogs = Vec::new();
                    for item in items {
                        let (dialog_id, label, shortcut) = match item {
                            Node::Dialog {
                                id,
                                button,
                                title,
                                shortcut,
                                ..
                            }
                            | Node::DynamicDialog {
                                id,
                                button,
                                title,
                                shortcut,
                                ..
                            } => (id, if button.trim().is_empty() { title } else { button }, shortcut),
                            _ => continue,
                        };
                        keys.push((shortcut.clone(), dialog_id.clone(), FocusKind::Dialog, label.clone()));
                        let before = self.order.len();
                        self.add(std::slice::from_ref(item), at);
                        // the dialog's own stop, not those of the fields in it
                        if let Some(stop) = self.order[before..]
                            .iter()
                            .position(|stop| stop.kind == FocusKind::Dialog && stop.key == *dialog_id)
                        {
                            self.order.remove(before + stop);
                        }
                        dialogs.push((dialog_id.clone(), label.clone()));
                    }
                    // the menu's own stops (a dialog among its items) were indexed above; their keys are the menu's
                    self.shortcuts
                        .retain(|key| !keys.iter().any(|(_, target, ..)| *target == key.target));
                    for (shortcut, target, kind, label) in &keys {
                        self.add_shortcut(shortcut, target, *kind, label, at, Some(id));
                    }
                    self.menus.insert(
                        id.clone(),
                        MenuInfo {
                            text: text.clone(),
                            links,
                            dialogs,
                        },
                    );
                    self.push(id, FocusKind::Menu, at);
                }
                Node::Tree {
                    id,
                    url,
                    open_path,
                    parameters,
                    ..
                } => {
                    self.trees.insert(
                        id.clone(),
                        TreeInfo {
                            url: url.clone(),
                            open_path: open_path.clone(),
                            parameters: parameters.clone(),
                        },
                    );
                    self.push(id, FocusKind::Tree, at);
                }
                Node::Box {
                    id, initial, memory, c, ..
                } if !initial.is_empty() => {
                    self.boxes.insert(id.clone(), initial.clone());
                    if !memory.is_empty() {
                        self.box_memory.insert(id.clone(), memory.clone());
                    }
                    self.push(id, FocusKind::Toggle, at);
                    let mut inner = at.clone();
                    inner.boxes.push(id.clone());
                    self.add(c, &inner);
                }
                Node::Subscreen { id, kind, items, c, .. } => {
                    // A wizard's steps leave its disabled items out, as its bar does.
                    let wizard_items = crate::layout::wizard_items(items);
                    let items = if kind == "wizard" { &wizard_items } else { items };
                    // The deepest tab bar wins: Alt+N picks among the tabs nearest the content.
                    let tabs: Vec<TabInfo> = items
                        .iter()
                        .map(|item| TabInfo {
                            title: item.title.clone(),
                            // a disabled tab is not a link: Alt+N on it goes nowhere
                            url: if item.disabled { String::new() } else { item.url.clone() },
                            active: item.active,
                        })
                        .collect();
                    if kind == "wizard" {
                        self.add(c, at);
                        let (_, active) = crate::layout::wizard_steps(items);
                        for (link, step, text) in [
                            (crate::layout::wizard_back(id), active.checked_sub(1), "Back"),
                            (crate::layout::wizard_next(id), Some(active + 1), "Next"),
                        ] {
                            if let Some(step) = step.and_then(|step| tabs.get(step)) {
                                self.add_link(LinkInfo::to(&link, text, &step.url), true);
                                self.push(&link, FocusKind::Link, at);
                            }
                        }
                        self.wizard = Some(WizardInfo {
                            id: id.clone(),
                            steps: tabs,
                            active,
                        });
                        continue;
                    }
                    if tabs.len() > 1 && kind != "stack" {
                        self.tabs = tabs;
                    }
                    self.add(c, at);
                }
                Node::NumberCard {
                    id, title, value, url, ..
                } if !url.is_empty() => {
                    // Named by its title, so a reader of the links can tell the cards apart; the value when untitled.
                    let text = if title.is_empty() { value } else { title };
                    self.add_link(LinkInfo::to(id, text, url), true);
                    self.push(id, FocusKind::Link, at);
                }
                Node::Image { id, alt, url } if !url.is_empty() => {
                    self.add_link(
                        LinkInfo {
                            kind: "image".to_string(),
                            ..LinkInfo::to(id, alt, url)
                        },
                        true,
                    );
                    self.push(id, FocusKind::Link, at);
                }
                Node::Html { id, links, .. } => self.add_references(id, links, at),
                Node::Markdown { id, text, .. } => {
                    let (_, links) = crate::markdown::blocks(text);
                    self.add_references(id, &links, at);
                }
                Node::Component { id, name, props, base } => {
                    self.components.insert(
                        id.clone(),
                        ComponentInfo {
                            name: name.clone(),
                            props: props.clone(),
                            base: base.clone(),
                        },
                    );
                    self.push(id, FocusKind::Component, at);
                }
                other => self.add(other.children(), at),
            }
        }
    }

    fn add_field(&mut self, node: &Node, at: &At) {
        let Node::Field {
            id,
            name,
            title,
            required,
            maxlength,
            rules,
            tooltip,
            visible_when,
            require_when,
            w,
        } = node
        else {
            return;
        };
        self.fields.insert(
            id.clone(),
            FieldInfo {
                id: id.clone(),
                name: name.clone(),
                title: title.clone(),
                form: at.form.clone(),
                list: at.list.clone(),
                required: *required,
                maxlength: *maxlength,
                rules: rules.clone(),
                tooltip: tooltip.clone(),
                visible_when: visible_when.clone(),
                require_when: require_when.clone(),
                widget: w.clone(),
            },
        );
        for (key, kind) in focus_parts(id, w) {
            self.order.push(FocusItem {
                key,
                node: id.clone(),
                kind,
                scope: at.scope.clone(),
                boxes: at.boxes.clone(),
            });
        }
        if let Widget::Submit { text, shortcut, .. } = w {
            let label = if text.trim().is_empty() { title } else { text };
            self.add_shortcut(shortcut, id, FocusKind::Button, label, at, None);
        }
    }

    /// The key of a screen action, when its `shortcut` is one ([`moqui_lib::shortcut::parse`]).
    fn add_shortcut(
        &mut self,
        shortcut: &str,
        target: &str,
        kind: FocusKind,
        label: &str,
        at: &At,
        menu: Option<&str>,
    ) {
        let Some(key) = moqui_lib::shortcut::parse(shortcut) else {
            return;
        };
        self.shortcuts.push(Shortcut {
            key,
            target: target.to_string(),
            kind,
            label: crate::model::clean_text(label).trim().to_string(),
            scope: at.scope.clone(),
            menu: menu.map(str::to_string),
        });
    }

    /// The keys that act in `scope`, the first of each key: a button menu's items are left out, as they act in the
    /// menu.
    pub fn shortcuts_in(&self, scope: &Scope) -> Vec<&Shortcut> {
        let mut out: Vec<&Shortcut> = Vec::new();
        for shortcut in &self.shortcuts {
            if shortcut.scope == *scope && shortcut.menu.is_none() && !out.iter().any(|seen| seen.key == shortcut.key) {
                out.push(shortcut);
            }
        }
        out
    }

    /// A list: its rows' links, and when it posts, the fields of each row with the form they go in (the row's own, or
    /// the list's multi form), each row's fields focused in its row editor. When it does not, a row's click-to-edit
    /// values are its fields.
    fn add_list(&mut self, list: &FormList, at: &At) {
        self.lists.insert(list.id.clone(), list.clone());
        if at.in_entry {
            let lists = self.repeated_lists.entry(repeated(&list.id)).or_default();
            lists.push(list.id.clone());
        }
        self.push(&list.id, FocusKind::List, at);
        let posts = !list.transition_url.is_empty();
        let mut multi_fields = Vec::new();
        let mut multi_hidden: Vec<(String, String)> = list
            .hidden
            .iter()
            .map(|item| (item.name.clone(), item.value.clone()))
            .collect();
        for (row_at, row) in list.rows.iter().enumerate() {
            let form = if list.multi {
                list.id.clone()
            } else {
                format!("{}#{row_at}", list.id)
            };
            let row_scope = At {
                scope: Scope::Row(list.id.clone(), row_at),
                form: posts.then(|| form.clone()),
                list: None,
                ..at.clone()
            };
            let mut fields = Vec::new();
            for cell in &row.cells {
                for inner in cell.nodes() {
                    match inner {
                        Node::Link { .. } => {
                            if let Some(link) = LinkInfo::of_node(inner) {
                                // the id of a row without one of its own is its number
                                let name = link.id.strip_suffix(&format!(".{row_at}"));
                                let name = name.filter(|_| row.id.is_empty() || row.id == row_at.to_string());
                                // and in a list of an entry another row of another list may have the same
                                let name = if at.in_entry {
                                    Some(format!("{}#", repeated(&list.id)))
                                } else {
                                    name.map(|name| format!("{name}.~"))
                                };
                                if let Some(name) = name {
                                    self.repeated_links.entry(name).or_default().push(link.id.clone());
                                }
                                self.add_link(link, true);
                            }
                        }
                        Node::Field { id, w, .. } if posts || matches!(w, Widget::Editable { .. }) => {
                            self.add_field(inner, &row_scope);
                            fields.push(id.clone());
                        }
                        // A dialog of the row (a View per row): not in the focus order, F10 offers the current row's.
                        Node::DynamicDialog {
                            id,
                            url,
                            button,
                            title,
                            keep_open,
                            keep_values,
                            c,
                            ..
                        } => {
                            let shown = if title.is_empty() { button } else { title };
                            self.dialogs.insert(id.clone(), shown.clone());
                            self.add_keep_open(id, *keep_open, keep_values);
                            self.dynamic.insert(
                                id.clone(),
                                DynamicInfo {
                                    url: url.clone(),
                                    dialog: true,
                                },
                            );
                            self.row_dialogs
                                .entry((list.id.clone(), row_at))
                                .or_default()
                                .push(id.clone());
                            let inner_at = At {
                                scope: Scope::Dialog(id.clone()),
                                form: None,
                                list: None,
                                repeated: false,
                                in_entry: true,
                                ..at.clone()
                            };
                            self.add(c, &inner_at);
                        }
                        // A container-dialog of the row (an Edit per row): its body came with the row; F10 offers it.
                        Node::Dialog {
                            id,
                            button,
                            title,
                            keep_open,
                            keep_values,
                            c,
                            ..
                        } => {
                            let shown = if title.is_empty() { button } else { title };
                            self.dialogs.insert(id.clone(), shown.clone());
                            self.add_keep_open(id, *keep_open, keep_values);
                            self.row_dialogs
                                .entry((list.id.clone(), row_at))
                                .or_default()
                                .push(id.clone());
                            let inner_at = At {
                                scope: Scope::Dialog(id.clone()),
                                form: None,
                                list: None,
                                repeated: false,
                                in_entry: true,
                                ..at.clone()
                            };
                            self.add(c, &inner_at);
                        }
                        _ => {}
                    }
                }
            }
            if fields.is_empty() {
                continue;
            }
            if !posts {
                self.rows
                    .insert((list.id.clone(), row_at), RowInfo { form: None, fields });
                continue;
            }
            let row_hidden = row.hidden.iter().map(|item| (item.name.clone(), item.value.clone()));
            if list.multi {
                multi_fields.extend(fields.iter().cloned());
                multi_hidden.extend(row_hidden);
            } else {
                let mut hidden = multi_hidden.clone();
                hidden.extend(row_hidden);
                let mut row_form = list_form(list, &form, fields.clone(), hidden);
                if !list.dom_id.is_empty() {
                    row_form.dom_id = format!("{}_{row_at}", list.dom_id);
                }
                self.forms.insert(form.clone(), row_form);
            }
            self.rows.insert(
                (list.id.clone(), row_at),
                RowInfo {
                    form: Some(form),
                    fields,
                },
            );
        }
        if list.multi && posts {
            let buttons = At {
                form: Some(list.id.clone()),
                list: None,
                ..at.clone()
            };
            for node in &list.buttons {
                if let Node::Field { id, .. } = node {
                    self.add_field(node, &buttons);
                    multi_fields.push(id.clone());
                }
            }
            self.forms
                .insert(list.id.clone(), list_form(list, &list.id, multi_fields, multi_hidden));
        }
        let find = At {
            scope: Scope::Find(list.id.clone()),
            form: None,
            list: Some(list.id.clone()),
            selection: None,
            boxes: at.boxes.clone(),
            repeated: false,
            in_entry: false,
        };
        self.add(&list.header_fields, &find);
        self.add(&list.c, at);
    }

    /// The numbered links of an `html` or `markdown` node, each a link to follow.
    fn add_references(&mut self, id: &str, links: &[crate::model::HtmlLink], at: &At) {
        for (n, link) in links.iter().enumerate() {
            let key = crate::layout::ref_id(id, n + 1);
            self.add_link(LinkInfo::to(&key, &link.text, &link.url), true);
            self.push(&key, FocusKind::Link, at);
        }
    }

    /// A `keep-open` dialog, with the names of its `keep-values` fields.
    fn add_keep_open(&mut self, id: &str, keep_open: bool, keep_values: &[String]) {
        if keep_open {
            self.keep_open.insert(id.to_string(), keep_values.to_vec());
        }
    }

    /// A link the screen has. One shown on the screen is numbered for `#`; a menu's item is not, as it is not shown.
    fn add_link(&mut self, link: LinkInfo, numbered: bool) {
        if numbered && !link.disabled && !link.url.is_empty() && !self.links.contains_key(&link.id) {
            self.link_order.push(link.id.clone());
        }
        self.links.insert(link.id.clone(), link);
    }

    fn push(&mut self, id: &str, kind: FocusKind, at: &At) {
        self.order.push(FocusItem {
            key: id.to_string(),
            node: id.to_string(),
            kind,
            scope: at.scope.clone(),
            boxes: at.boxes.clone(),
        });
    }

    /// The form a field or button posts with.
    pub fn form_of(&self, field_id: &str) -> Option<&FormInfo> {
        self.fields
            .get(field_id)
            .and_then(|field| field.form.as_ref())
            .and_then(|form| self.forms.get(form))
            .or_else(|| self.forms.get(field_id))
    }

    /// The values every field starts with, by buffer key.
    pub fn initial_values(&self) -> BTreeMap<String, String> {
        let mut out = BTreeMap::new();
        for field in self.fields.values() {
            for (key, value) in initial_parts(&field.id, &field.widget) {
                out.insert(key, value);
            }
        }
        out
    }

    /// Whether a field shows: the rule of its `visible-when` holds for the field it names (in the same form).
    pub fn visible(&self, field_id: &str, values: &dyn Fn(&str) -> String) -> bool {
        self.visible_at(field_id, values, 0)
    }

    /// Whether a field is required now: its `required`, or the rule of its `require-when`, while it shows.
    pub fn required(&self, field_id: &str, values: &dyn Fn(&str) -> String) -> bool {
        let Some(field) = self.fields.get(field_id) else {
            return false;
        };
        let by_rule = || {
            field
                .require_when
                .as_ref()
                .is_some_and(|when| when.holds(&self.rule_value(field, when, values, 0)))
        };
        (field.required || by_rule()) && self.visible(field_id, values)
    }

    /// [`Self::visible`] at a depth of the chain of rules: a field a hidden field's value decides counts that value as
    /// empty, followed a few fields deep so a cycle of rules ends.
    fn visible_at(&self, field_id: &str, values: &dyn Fn(&str) -> String, depth: usize) -> bool {
        let Some(field) = self.fields.get(field_id) else {
            return true;
        };
        field
            .visible_when
            .as_ref()
            .is_none_or(|when| when.holds(&self.rule_value(field, when, values, depth)))
    }

    /// The value of the field a rule of `field` names, in its form: empty while that field is hidden by a rule itself.
    fn rule_value(
        &self,
        field: &FieldInfo,
        when: &VisibleWhen,
        values: &dyn Fn(&str) -> String,
        depth: usize,
    ) -> String {
        const MAX_DEPTH: usize = 8;
        let Some(other) = self.sibling(field, &when.field) else {
            return String::new();
        };
        if depth < MAX_DEPTH && other.visible_when.is_some() && !self.visible_at(&other.id, values, depth + 1) {
            return String::new();
        }
        values(&other.id)
    }

    /// The field ids whose `visible-when` names `name`.
    pub fn watched_by(&self, name: &str) -> bool {
        self.fields.values().any(|field| {
            field.visible_when.as_ref().is_some_and(|when| when.field == name)
                || field.require_when.as_ref().is_some_and(|when| when.field == name)
        })
    }

    /// The drop-downs that depend on the field `name`.
    pub fn dependents(&self, name: &str) -> Vec<String> {
        self.fields
            .values()
            .filter(|field| match &field.widget {
                Widget::DropDown {
                    options_url,
                    depends_on,
                    ..
                } => !options_url.is_empty() && depends_on.values().any(|dep| names_field(dep, name, &field.name)),
                _ => false,
            })
            .map(|field| field.id.clone())
            .collect()
    }

    /// The url and parameters of a drop-down's options: its fixed parameters, then each depends-on field's value.
    pub fn option_query(
        &self,
        field_id: &str,
        values: &dyn Fn(&str) -> String,
    ) -> Option<(String, BTreeMap<String, String>)> {
        let field = self.fields.get(field_id)?;
        let Widget::DropDown {
            options_url,
            options_parameters,
            depends_on,
            ..
        } = &field.widget
        else {
            return None;
        };
        if options_url.is_empty() {
            return None;
        }
        let mut params = options_parameters.clone();
        for (parameter, name) in depends_on {
            if let Some(other) = self.sibling(field, name) {
                params.insert(parameter.clone(), values(&other.id));
            }
        }
        Some((options_url.clone(), params))
    }

    /// The field named `name` in the form of `of`. In a multi form a row's fields are `name_N`, and what a row's field
    /// depends on is named without the row, so the row's own field of that name is found.
    pub fn sibling(&self, of: &FieldInfo, name: &str) -> Option<&FieldInfo> {
        let same = |other: &&FieldInfo, wanted: &str| other.form == of.form && other.name == wanted;
        self.fields.values().find(|other| same(other, name)).or_else(|| {
            let suffix = row_suffix(&of.name);
            if suffix.is_empty() {
                return None;
            }
            let wanted = format!("{name}{suffix}");
            self.fields.values().find(|other| same(other, &wanted))
        })
    }

    pub fn choices(&self, field_id: &str) -> &[Choice] {
        // a date period's period part (`id#period`) chooses from the field's period choices
        if let Some(id) = field_id.strip_suffix("#period") {
            return match self.fields.get(id).map(|field| &field.widget) {
                Some(Widget::DatePeriod { choices, .. }) => choices,
                _ => &[],
            };
        }
        // a time range's range part (`id#range`) chooses from its quick ranges
        if let Some(id) = field_id.strip_suffix("#range") {
            return match self.fields.get(id).map(|field| &field.widget) {
                Some(Widget::TimeRange { choices, .. }) => choices,
                _ => &[],
            };
        }
        match self.fields.get(field_id).map(|field| &field.widget) {
            Some(Widget::DropDown { options, .. } | Widget::Radio { options, .. } | Widget::Check { options, .. }) => {
                options
            }
            _ => &[],
        }
    }

    pub fn set_choices(&mut self, field_id: &str, choices: Vec<Choice>) {
        if let Some(FieldInfo {
            widget: Widget::DropDown { options, .. },
            ..
        }) = self.fields.get_mut(field_id)
        {
            *options = choices;
        }
    }
}

/// The `_N` of a multi form's row field (`orgId_3`), else empty.
pub fn row_suffix(name: &str) -> &str {
    match name.rsplit_once('_') {
        Some((head, digits)) if !digits.is_empty() && digits.chars().all(|ch| ch.is_ascii_digit()) => {
            name.get(head.len()..).unwrap_or_default()
        }
        _ => "",
    }
}

/// Whether a depends-on entry `dep` of the field `target` names the field `changed`: by its name, or in a multi form
/// row by its name without the row's `_N`.
pub fn names_field(dep: &str, changed: &str, target: &str) -> bool {
    if dep == changed {
        return true;
    }
    let suffix = row_suffix(changed);
    !suffix.is_empty() && row_suffix(target) == suffix && changed.strip_suffix(suffix) == Some(dep)
}

/// The form of a list's row, or of all its rows (multi): it posts to the list's transition.
fn list_form(list: &FormList, id: &str, fields: Vec<String>, hidden: Vec<(String, String)>) -> FormInfo {
    FormInfo {
        exclude_empty_fields: false,
        id: id.to_string(),
        name: list.name.clone(),
        transition_url: list.transition_url.clone(),
        method: "post".to_string(),
        hidden,
        submit_message: String::new(),
        background_submit: false,
        background_reload_id: String::new(),
        background_hide_id: String::new(),
        fields,
        selection: None,
        multipart: false,
        dom_id: list.dom_id.clone(),
        writes: list.writes,
        focus_field: String::new(),
        co_edit: String::new(),
        list_row: true,
    }
}

/// Whether the value of `field`, or what it offers, is asked for with that of the field `name`.
pub fn depends_on(field: &FieldInfo, name: &str) -> bool {
    match &field.widget {
        Widget::DropDown { depends_on, .. }
        | Widget::TextLine { depends_on, .. }
        | Widget::TextArea { depends_on, .. } => depends_on.values().any(|dep| names_field(dep, name, &field.name)),
        _ => false,
    }
}

/// The focusable parts of a field: one item, two for a from/thru find, none for a display or hidden field.
fn focus_parts(id: &str, widget: &Widget) -> Vec<(String, FocusKind)> {
    let one = |kind| vec![(id.to_string(), kind)];
    match widget {
        Widget::TextLine { .. } | Widget::TextFind { .. } | Widget::DateTime { .. } | Widget::Password {} => {
            one(FocusKind::Text)
        }
        Widget::TextArea { read_only, .. } => {
            if *read_only {
                Vec::new()
            } else {
                one(FocusKind::Text)
            }
        }
        Widget::DateFind { .. } | Widget::RangeFind { .. } => vec![
            (format!("{id}#from"), FocusKind::Text),
            (format!("{id}#thru"), FocusKind::Text),
        ],
        Widget::TimeRange { .. } => vec![
            (format!("{id}#range"), FocusKind::DropDown),
            (format!("{id}#from"), FocusKind::Text),
            (format!("{id}#thru"), FocusKind::Text),
        ],
        Widget::DatePeriod { .. } => vec![
            (format!("{id}#period"), FocusKind::DropDown),
            (format!("{id}#from"), FocusKind::Text),
            (format!("{id}#thru"), FocusKind::Text),
        ],
        Widget::DropDown { .. } => one(FocusKind::DropDown),
        Widget::Check { .. } => one(FocusKind::Check),
        Widget::Radio { .. } => one(FocusKind::Radio),
        Widget::Submit { .. } | Widget::Reset { .. } => one(FocusKind::Button),
        Widget::Editable { .. } => one(FocusKind::Edit),
        Widget::Display { .. }
        | Widget::Hidden { .. }
        | Widget::File { .. }
        | Widget::Label { .. }
        | Widget::Image { .. } => Vec::new(),
    }
}

/// The buffer keys and starting values of a field.
fn initial_parts(id: &str, widget: &Widget) -> Vec<(String, String)> {
    let main = |value: &str| vec![(id.to_string(), value.to_string())];
    let part = |name: &str, value: &str| (format!("{id}#{name}"), value.to_string());
    let yes = |flag: bool| if flag { "Y" } else { "N" };
    match widget {
        Widget::TextLine { value, .. }
        | Widget::TextArea { value, .. }
        | Widget::DateTime { value, .. }
        | Widget::Radio { value, .. }
        | Widget::Hidden { value } => main(value),
        Widget::Check { value, .. } => main(&choice_buffer(value)),
        Widget::Password {} => main(""),
        Widget::TextFind { value, op, not, ic, .. } => vec![
            (id.to_string(), value.clone()),
            part("op", if op.is_empty() { "contains" } else { op }),
            part("not", yes(*not)),
            part("ic", yes(*ic)),
        ],
        Widget::DropDown {
            value,
            options,
            multiple,
            show_not,
            not,
            ..
        } => {
            let value = if *multiple {
                choice_buffer(value)
            } else if value.is_empty() {
                takes_first(widget, options).unwrap_or_default()
            } else {
                value.clone()
            };
            let mut out = main(&value);
            if *show_not {
                out.push(part("not", yes(*not)));
            }
            out
        }
        Widget::DateFind { from, thru, .. } | Widget::RangeFind { from, thru } => {
            vec![part("from", from), part("thru", thru)]
        }
        Widget::TimeRange { from, thru, .. } => vec![
            part("range", &format!("{from}|{thru}")),
            part("from", from),
            part("thru", thru),
        ],
        Widget::DatePeriod {
            period,
            poffset,
            from,
            thru,
            ..
        } => {
            let chosen = if period.is_empty() {
                String::new()
            } else {
                format!("{period}:{}", if poffset.is_empty() { "0" } else { poffset })
            };
            vec![part("period", &chosen), part("from", from), part("thru", thru)]
        }
        Widget::Display { value, .. } => value.as_deref().map(main).unwrap_or_default(),
        Widget::Submit { .. }
        | Widget::Reset { .. }
        | Widget::File { .. }
        | Widget::Label { .. }
        | Widget::Image { .. }
        | Widget::Editable { .. } => Vec::new(),
    }
}

/// The value a drop-down with none takes from its options, as the browser's does: the first option, when the drop-down
/// may not be empty, is not multiple and the first option has a value, unless `required-manual-select` leaves the
/// choice to the user (any but one option, or one that submits on select). None for any other widget.
pub fn takes_first(widget: &Widget, options: &[Choice]) -> Option<String> {
    let Widget::DropDown {
        multiple,
        allow_empty,
        required_manual_select,
        submit_on_select,
        ..
    } = widget
    else {
        return None;
    };
    let first = options.first().filter(|first| !first.value.is_empty())?;
    let manual = *required_manual_select && (*submit_on_select || options.len() != 1);
    (!*multiple && !*allow_empty && !manual).then(|| first.value.clone())
}

/// List-valued choices arrive as JSON text; the picker and painter share comma-separated edit buffers.
/// Scalar Y/N and existing comma-separated values retain their representation.
fn choice_buffer(value: &str) -> String {
    match serde_json::from_str::<Vec<serde_json::Value>>(value) {
        Ok(values) => values
            .iter()
            .map(|value| match value {
                serde_json::Value::String(text) => text.clone(),
                other => other.to_string(),
            })
            .collect::<Vec<_>>()
            .join(","),
        Err(_) => value.to_string(),
    }
}

/// The request parameters of one field, from its buffers.
pub fn field_parameters(field: &FieldInfo, values: &dyn Fn(&str) -> String) -> Vec<(String, String)> {
    let id = &field.id;
    let name = &field.name;
    let part = |suffix: &str| values(&format!("{id}#{suffix}"));
    match &field.widget {
        Widget::TextLine { input_type, .. } if input_type == "number" => {
            vec![(name.clone(), sent_number(values(id)))]
        }
        Widget::TextLine { .. }
        | Widget::DateTime { .. }
        | Widget::Check { .. }
        | Widget::Radio { .. }
        | Widget::Hidden { .. }
        | Widget::Password {} => vec![(name.clone(), values(id))],
        Widget::TextArea { read_only, .. } => {
            if *read_only {
                Vec::new()
            } else {
                vec![(name.clone(), values(id))]
            }
        }
        Widget::TextFind { .. } => vec![
            (name.clone(), values(id)),
            (format!("{name}_op"), part("op")),
            (format!("{name}_not"), part("not")),
            (format!("{name}_ic"), part("ic")),
        ],
        Widget::DropDown { show_not, multiple, .. } => {
            let mut out = vec![(name.clone(), values(id))];
            if *multiple && values(id).contains(',') {
                out.push((format!("{name}_op"), "in".to_string()));
            }
            if *show_not {
                out.push((format!("{name}_not"), part("not")));
            }
            out
        }
        Widget::DateFind { .. } | Widget::RangeFind { .. } => vec![
            (format!("{name}_from"), part("from")),
            (format!("{name}_thru"), part("thru")),
        ],
        // the two texts; the range part only fills them
        Widget::TimeRange {
            from_name, thru_name, ..
        } => vec![(from_name.clone(), part("from")), (thru_name.clone(), part("thru"))],
        // a chosen period (`30d:-1`) is the range, counted from the date the field came with; else from and thru
        Widget::DatePeriod { pdate, .. } => {
            let chosen = part("period");
            let (period, offset) = chosen.split_once(':').unwrap_or((chosen.as_str(), ""));
            let pdate = if period.is_empty() { "" } else { pdate.as_str() };
            vec![
                (format!("{name}_period"), period.to_string()),
                (format!("{name}_poffset"), offset.to_string()),
                (format!("{name}_pdate"), pdate.to_string()),
                (format!("{name}_from"), part("from")),
                (format!("{name}_thru"), part("thru")),
            ]
        }
        Widget::Display { value, .. } => {
            if value.is_some() {
                vec![(name.clone(), values(id))]
            } else {
                Vec::new()
            }
        }
        Widget::Submit { .. }
        | Widget::Reset { .. }
        | Widget::File { .. }
        | Widget::Label { .. }
        | Widget::Image { .. }
        | Widget::Editable { .. } => Vec::new(),
    }
}

/// The value of a number input as it is sent: a plain number (`65000.5`), as a browser's is in every locale. The server
/// reads `1.234` as 1,234 where the user's locale groups with a `.`, so that one gets a zero, as the browser's page
/// sends it (`sendNumbers` in MoquiLib.js).
fn sent_number(value: String) -> String {
    let digits = |part: &str| part.bytes().all(|byte| byte.is_ascii_digit());
    let ambiguous = value
        .strip_prefix('-')
        .unwrap_or(&value)
        .split_once('.')
        .is_some_and(|(whole, part)| matches!(whole.len(), 1..=3) && part.len() == 3 && digits(whole) && digits(part));
    if ambiguous {
        value + "0"
    } else {
        value
    }
}

/// The request parameter names of a field with the buffer key each one is posted from: `name` from the field's own
/// key, `name_from` from `id#from`. What the browser's form names a value maps to a key by this.
pub fn parameter_keys(field: &FieldInfo) -> Vec<(String, String)> {
    let keys = field_keys(field);
    field_parameters(field, &|key| key.to_string())
        .into_iter()
        .filter(|(_, key)| keys.contains(key))
        .collect()
}

/// Whether what is typed in the field is merged with what others changed of the text it was made from, by its transition.
pub fn is_merged(field: &FieldInfo) -> bool {
    matches!(field.widget, Widget::TextArea { merge: true, .. })
}

/// The buffer keys of a field, so a save drops exactly its edits.
pub fn field_keys(field: &FieldInfo) -> Vec<String> {
    initial_parts(&field.id, &field.widget)
        .into_iter()
        .map(|(key, _)| key)
        .collect()
}

/// Successful controls, as Java's forms: empty text is explicit unless the form excludes empty fields.
pub fn posted(
    index: &Index,
    field_ids: &[String],
    hidden: &[(String, String)],
    values: &dyn Fn(&str) -> String,
    exclude_empty_fields: bool,
) -> BTreeMap<String, String> {
    let mut out: BTreeMap<String, String> = hidden.iter().cloned().collect();
    for id in field_ids {
        let Some(field) = index.fields.get(id) else {
            continue;
        };
        if !index.visible(id, values) {
            continue;
        }
        for (name, value) in field_parameters(field, values) {
            if value.is_empty() && exclude_empty_fields {
                continue;
            }
            out.insert(name, value);
        }
    }
    if exclude_empty_fields {
        out.retain(|_, value| !value.is_empty());
    }
    out
}

/// The checks of section 1.7 made before a submit, as `(buffer key, message)`: required, length, the field's rules, and
/// a date that does not read in its format.
pub fn check(index: &Index, field_ids: &[String], values: &dyn Fn(&str) -> String) -> Vec<(String, String)> {
    let mut marks = Vec::new();
    for id in field_ids {
        let Some(field) = index.fields.get(id) else {
            continue;
        };
        if !index.visible(id, values) || matches!(field.widget, Widget::Display { .. } | Widget::Hidden { .. }) {
            continue;
        }
        let value = values(id);
        if index.required(id, values) && value.trim().is_empty() && !matches!(field.widget, Widget::Submit { .. }) {
            marks.push((id.clone(), "A value is required".to_string()));
            continue;
        }
        let limit = usize::try_from(field.maxlength).unwrap_or(usize::MAX);
        if field.maxlength > 0 && value.chars().count() > limit {
            marks.push((id.clone(), format!("At most {limit} characters")));
            continue;
        }
        if let Some(message) = field.rules.iter().find_map(|rule| broken_rule(rule, &value)) {
            marks.push((id.clone(), message));
            continue;
        }
        if let Widget::DateTime { format, date_type, .. } = &field.widget {
            if !value.is_empty() && !date_reads(&value, format, date_type) {
                marks.push((
                    id.clone(),
                    format!("Not a date in the form {}", shown_format(format, date_type)),
                ));
            }
        }
    }
    marks
}

fn broken_rule(rule: &Rule, value: &str) -> Option<String> {
    if value.is_empty() {
        return None;
    }
    let message = |text: &str, fallback: &str| {
        if text.is_empty() {
            fallback.to_string()
        } else {
            text.to_string()
        }
    };
    match rule {
        Rule::Number { message: text } => parse_number(value)
            .is_none()
            .then(|| message(text, "Please enter a valid number")),
        Rule::Integer { message: text } => {
            let whole = value.trim().trim_start_matches(['-', '+']);
            (whole.is_empty() || !whole.chars().all(|ch| ch.is_ascii_digit() || ch == ','))
                .then(|| message(text, "Please enter a valid whole number"))
        }
        Rule::Pattern { pattern, message: text } => match regex::Regex::new(pattern) {
            Ok(re) => (!re.is_match(value)).then(|| message(text, "The value is not in the right form")),
            // A JavaScript pattern this engine does not read: the server checks it again.
            Err(_) => None,
        },
        Rule::Range {
            min,
            min_eq,
            max,
            max_eq,
            message: text,
        } => {
            let Some(number) = parse_number(value) else {
                return Some(message(text, "Please enter a valid number"));
            };
            let bound = |text: &Option<String>| text.as_deref().and_then(parse_number);
            let low = bound(min).is_some_and(|low| if *min_eq { number < low } else { number <= low });
            let high = bound(max).is_some_and(|high| if *max_eq { number > high } else { number >= high });
            (low || high).then(|| message(text, "The number is out of range"))
        }
        Rule::Other => None,
    }
}

/// A number as a person types one: digits with grouping commas, a point, a sign.
fn parse_number(text: &str) -> Option<f64> {
    text.trim().replace(',', "").parse::<f64>().ok()
}

/// The Java date pattern as strftime, or None when it has a letter this does not map.
fn strftime_of(format: &str) -> Option<String> {
    let mut out = String::new();
    let chars: Vec<char> = format.chars().collect();
    let mut index = 0;
    while index < chars.len() {
        let ch = chars[index];
        let mut run = 1;
        while index + run < chars.len() && chars[index + run] == ch {
            run += 1;
        }
        let piece = match (ch, run) {
            ('y', 4) => "%Y",
            ('y', 2) => "%y",
            ('M', 2) => "%m",
            ('M', 3) => "%b",
            ('d', 2) => "%d",
            ('H', 2) => "%H",
            ('h', 2) => "%I",
            ('m', 2) => "%M",
            ('s', 2) => "%S",
            ('a', 1) => "%p",
            (letter, _) if letter.is_ascii_alphabetic() => return None,
            _ => "",
        };
        if piece.is_empty() {
            for _ in 0..run {
                out.push(ch);
            }
        } else {
            out.push_str(piece);
        }
        index += run;
    }
    Some(out)
}

/// The format of a date field as `strftime`; none when it holds what this does not map.
pub fn strftime(format: &str, date_type: &str) -> Option<String> {
    strftime_of(&date_pattern(format, date_type))
}

fn date_pattern(format: &str, date_type: &str) -> String {
    if !format.is_empty() {
        return format.to_string();
    }
    match date_type {
        "date" => "yyyy-MM-dd".to_string(),
        "time" => "HH:mm".to_string(),
        _ => "yyyy-MM-dd HH:mm".to_string(),
    }
}

pub fn shown_format(format: &str, date_type: &str) -> String {
    date_pattern(format, date_type)
}

/// Whether `value` reads as a date, time or timestamp in `format` (a Java pattern). A pattern this does not map is
/// not checked here; the server checks it.
pub fn date_reads(value: &str, format: &str, date_type: &str) -> bool {
    let pattern = date_pattern(format, date_type);
    let Some(strf) = strftime_of(&pattern) else {
        return true;
    };
    let value = value.trim();
    match date_type {
        "date" => jiff::civil::Date::strptime(&strf, value).is_ok(),
        "time" => jiff::civil::Time::strptime(&strf, value).is_ok(),
        _ => {
            jiff::civil::DateTime::strptime(&strf, value).is_ok()
                // A timestamp field also takes a date alone, as the server does.
                || jiff::civil::Date::strptime("%Y-%m-%d", value).is_ok()
        }
    }
}

/// The date a field's text names, for the picker to start at; today when it names none.
pub fn date_of(value: &str, format: &str, date_type: &str) -> jiff::civil::Date {
    let pattern = date_pattern(format, date_type);
    let parsed = strftime_of(&pattern).and_then(|strf| match date_type {
        "date" => jiff::civil::Date::strptime(&strf, value.trim()).ok(),
        "time" => None,
        _ => jiff::civil::DateTime::strptime(&strf, value.trim())
            .map(|dt| dt.date())
            .ok()
            .or_else(|| jiff::civil::Date::strptime("%Y-%m-%d", value.trim()).ok()),
    });
    parsed.unwrap_or_else(|| jiff::ZonedDateTime::now().date())
}

/// `date` written in the field's format; a timestamp keeps the time it had, or midnight.
pub fn date_text(date: jiff::civil::Date, previous: &str, format: &str, date_type: &str) -> String {
    let pattern = date_pattern(format, date_type);
    let Some(strf) = strftime_of(&pattern) else {
        return date.to_string();
    };
    match date_type {
        "date" => date.strftime(&strf).to_string(),
        _ => {
            let time = jiff::civil::DateTime::strptime(&strf, previous.trim())
                .map(|dt| dt.time())
                .unwrap_or(jiff::civil::Time::midnight());
            date.to_datetime(time).strftime(&strf).to_string()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_suffix_is_an_underscore_and_digits_at_the_end() {
        assert_eq!(row_suffix("orgId_3"), "_3");
        assert_eq!(row_suffix("party_id_12"), "_12");
        assert_eq!(row_suffix("orgId_"), "");
        assert_eq!(row_suffix("orgId_3a"), "");
        assert_eq!(row_suffix("orgId"), "");
        assert_eq!(row_suffix("名前_7"), "_7");
    }

    #[test]
    fn a_json_list_of_choices_is_a_comma_buffer() {
        assert_eq!(choice_buffer(r#"["1","2","3"]"#), "1,2,3");
        assert_eq!(choice_buffer("[1,2,3]"), "1,2,3");
        assert_eq!(choice_buffer("[]"), "");
        assert_eq!(choice_buffer("Y"), "Y");
        assert_eq!(choice_buffer("1,2"), "1,2");
    }

    #[test]
    fn a_number_input_sends_a_plain_number_no_locale_reads_as_a_grouped_one() {
        for (value, sent) in [
            ("65000", "65000"),
            ("65000.5", "65000.5"),
            ("1.234", "1.2340"),
            ("-12.345", "-12.3450"),
            ("1234.567", "1234.567"),
            ("1.23", "1.23"),
            ("", ""),
            ("1.2e4", "1.2e4"),
        ] {
            assert_eq!(sent_number(value.to_string()), sent);
        }
    }

    #[test]
    fn rules_and_dates_are_checked() {
        let number = Rule::Number { message: String::new() };
        assert_eq!(broken_rule(&number, "1,234.5"), None);
        assert!(broken_rule(&number, "abc").is_some());
        let pattern = Rule::Pattern {
            pattern: r"^\d*$".to_string(),
            message: "digits".to_string(),
        };
        assert_eq!(broken_rule(&pattern, "12a").as_deref(), Some("digits"));
        let range = Rule::Range {
            min: Some("1".to_string()),
            min_eq: true,
            max: Some("10".to_string()),
            max_eq: false,
            message: String::new(),
        };
        assert_eq!(broken_rule(&range, "1"), None);
        assert!(broken_rule(&range, "10").is_some());
        assert!(date_reads("2026-10-20", "", "date"));
        assert!(!date_reads("2026-13-40", "", "date"));
        assert!(date_reads("2026-10-20 14:30", "", "date-time"));
        assert!(date_reads("10/20/2026", "MM/dd/yyyy", "date"));
        assert!(
            date_reads("whatever", "EEE d", "date"),
            "an unmapped pattern is the server's to check"
        );
        let day = jiff::civil::date(2026, 10, 21);
        assert_eq!(date_text(day, "2026-10-20 14:30", "", "date-time"), "2026-10-21 14:30");
    }

    #[test]
    fn a_time_range_posts_its_two_texts_by_their_names() {
        let widget = Widget::TimeRange {
            from_name: "from".to_string(),
            thru_name: "until".to_string(),
            from: "now-7d".to_string(),
            thru: "now".to_string(),
            choices: Vec::new(),
        };
        let keys: Vec<String> = focus_parts("t", &widget).into_iter().map(|(key, _)| key).collect();
        assert_eq!(keys, ["t#range", "t#from", "t#thru"]);
        assert_eq!(
            initial_parts("t", &widget)[0],
            ("t#range".to_string(), "now-7d|now".to_string())
        );
        let field = FieldInfo {
            id: "t".to_string(),
            name: "window".to_string(),
            title: String::new(),
            form: None,
            list: None,
            required: false,
            maxlength: 0,
            rules: Vec::new(),
            tooltip: String::new(),
            visible_when: None,
            require_when: None,
            widget,
        };
        let posted = field_parameters(&field, &|key: &str| match key {
            "t#from" => "2026-11-01".to_string(),
            "t#thru" => "now/d".to_string(),
            _ => "now-1h|now".to_string(),
        });
        assert_eq!(
            posted,
            [
                ("from".to_string(), "2026-11-01".to_string()),
                ("until".to_string(), "now/d".to_string())
            ]
        );
    }

    #[test]
    fn a_date_period_posts_its_chosen_period_or_its_range() {
        let field = FieldInfo {
            id: "f".to_string(),
            name: "entryDate".to_string(),
            title: String::new(),
            form: None,
            list: None,
            required: false,
            maxlength: 0,
            rules: Vec::new(),
            tooltip: String::new(),
            visible_when: None,
            require_when: None,
            widget: Widget::DatePeriod {
                choices: Vec::new(),
                period: "30d".to_string(),
                poffset: "-3".to_string(),
                pdate: "2026-10-17".to_string(),
                from: String::new(),
                thru: String::new(),
                allow_empty: true,
                time: false,
            },
        };
        let keys: Vec<String> = focus_parts("f", &field.widget)
            .into_iter()
            .map(|(key, _)| key)
            .collect();
        assert_eq!(keys, ["f#period", "f#from", "f#thru"]);
        assert_eq!(
            initial_parts("f", &field.widget)[0],
            ("f#period".to_string(), "30d:-3".to_string())
        );
        let posted = |period: &str| {
            field_parameters(&field, &|key: &str| match key {
                "f#period" => period.to_string(),
                "f#from" => "2026-01-01".to_string(),
                _ => String::new(),
            })
        };
        let value = |pairs: &[(String, String)], name: &str| {
            pairs
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.clone())
                .unwrap_or_default()
        };
        let chosen = posted("month:-1");
        assert_eq!(
            [
                value(&chosen, "entryDate_period"),
                value(&chosen, "entryDate_poffset"),
                value(&chosen, "entryDate_pdate")
            ],
            ["month", "-1", "2026-10-17"]
        );
        // with no period the range is the from and thru, with no period date
        let range = posted("");
        assert_eq!(
            [
                value(&range, "entryDate_period"),
                value(&range, "entryDate_pdate"),
                value(&range, "entryDate_from")
            ],
            ["", "", "2026-01-01"]
        );
    }
}
