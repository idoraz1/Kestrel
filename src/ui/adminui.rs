//! Screens for the people who run a group or a channel, like WhatsApp's: photo, join requests,
//! reported messages, member tags, channel details and followers. Also the About editor and
//! how many of a group's members are online.

use std::collections::HashSet;

use super::extra::{EditField, info_block, text_field, wrap_row};
use super::*;
use crate::admin::{Follower, JoinRequest, Reported};

/// Groups up to this many people show "N online" (each member is asked about separately,
/// so big groups would mean a burst of requests).
const ONLINE_MAX: usize = 24;
/// Join requests and reports are read again after this long.
const AGAIN: Duration = Duration::from_secs(60);

#[derive(Default)]
pub(super) struct AdminState {
    pub requests: HashMap<String, (Instant, Vec<JoinRequest>)>,
    pub reports: HashMap<String, (Instant, Vec<Reported>)>,
    pub followers: HashMap<String, Vec<Follower>>,
    /// Lists being fetched, so a slow answer isn't asked for twice.
    busy: HashSet<String>,
    /// The open group whose members' online state is followed.
    online: Option<OnlineWatch>,
}

struct OnlineWatch {
    group: String,
    people: Vec<String>,
    stop: Arc<tokio::sync::Notify>,
}

/// Leaving the group, or closing the window it's in, ends the following.
impl Drop for OnlineWatch {
    fn drop(&mut self) {
        self.stop.notify_one();
    }
}

/// WhatsApp's ready-made About lines.
const ABOUTS: [&str; 8] = ["Available", "Busy", "At school", "At work", "In a meeting", "At the gym", "Sleeping", "Urgent calls only"];
pub(super) const ABOUT_FOR: [(u64, &str); 5] = [(0, "Until I change it"), (3600, "1 hour"), (8 * 3600, "8 hours"), (24 * 3600, "24 hours"), (7 * 24 * 3600, "7 days")];
const ABOUT_EMOJI: [&str; 8] = ["", "💬", "💼", "📚", "🎮", "🏋", "✈", "🌙"];

impl KestrelApp {
    // ------------------------------------------------------------ N online

    /// Follow the open group's members while it's open: slowly, small groups only, and
    /// stop when you leave it.
    pub(super) fn follow_group_online(&mut self) {
        let open = self.selected.clone().filter(|j| j.ends_with("@g.us"));
        let people: Option<Vec<String>> = open.as_ref().and_then(|j| self.groups.get(j)).filter(|g| (2..=ONLINE_MAX + 1).contains(&g.participants.len())).map(|g| g.participants.iter().filter(|p| p.name != "You" && p.jid.contains('@')).map(|p| p.jid.clone()).collect());
        let want = open.filter(|_| people.is_some());
        if self.admin.online.as_ref().map(|w| &w.group) == want.as_ref() {
            return;
        }
        let people = people.unwrap_or_default();
        if let Some(old) = self.admin.online.take() {
            // no more news about them: an "online" left here would go stale
            for p in old.people.iter().filter(|p| !people.contains(p) && !self.core.wa.keeps_presence(p)) {
                self.presence.remove(p);
            }
        }
        let Some(group) = want else { return };
        let stop = Arc::new(tokio::sync::Notify::new());
        self.admin.online = Some(OnlineWatch { group, people: people.clone(), stop: stop.clone() });
        let core = self.core.clone();
        self.core.rt.spawn(async move { core.wa.follow_presence(&people, &stop).await });
    }

    /// Members of this group who are online now (not counting you).
    pub(super) fn online_count(&self, jid: &str) -> usize {
        self.admin
            .online
            .as_ref()
            .filter(|w| w.group == jid)
            .map(|w| w.people.iter().filter(|p| self.presence.get(*p).is_some_and(|s| s.0)).count())
            .unwrap_or(0)
    }

    // ------------------------------------------------------------ photos

    /// Take, upload or remove a photo; `view` adds "View photo" for this chat's picture.
    pub(super) fn photo_menu(&mut self, ui: &mut egui::Ui, to: cameraui::For, view: Option<&str>) {
        ui.set_min_width(180.0);
        if let Some(jid) = view {
            if btn(ui, tr("View photo")).clicked() {
                self.view_avatar(jid);
            }
        }
        if btn(ui, tr("Take photo")).clicked() {
            self.open_camera(to.clone());
        }
        if btn(ui, tr("Upload photo")).clicked() {
            let (tx, wake, to) = (self.done_tx.clone(), self.wake.clone(), to.clone());
            std::thread::spawn(move || {
                if let Some(f) = rfd::FileDialog::new().add_filter("Images", &["jpg", "jpeg", "png", "webp"]).pick_file() {
                    let _ = tx.send(Box::new(move |app: &mut KestrelApp| app.set_photo_of(to, Some(f))));
                    wake.request_repaint();
                }
            });
        }
        if danger_btn(ui, tr("Remove photo")).clicked() {
            self.set_photo_of(to, None);
        }
    }

    pub(super) fn view_avatar(&mut self, jid: &str) {
        let path = self.core.data_dir.join("avatars").join(format!("{}.jpg", jid.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect::<String>()));
        if path.exists() {
            open_with_system(&path);
        } else {
            self.notify(tr("No photo"));
        }
    }

    // ------------------------------------------------------------ group info

    /// Ask for a list again if it's old; one request at a time.
    fn admin_due(&mut self, key: String, at: Option<Instant>) -> bool {
        at.is_none_or(|t| t.elapsed() > AGAIN) && self.admin.busy.insert(key)
    }

    /// People waiting to join, with approve and decline.
    pub(super) fn join_requests_block(&mut self, ui: &mut egui::Ui, jid: &str) {
        let key = format!("req|{jid}");
        if self.admin_due(key.clone(), self.admin.requests.get(jid).map(|r| r.0)) {
            let (core, j) = (self.core.clone(), jid.to_string());
            let j2 = j.clone();
            self.task(async move { Ok(core.wa.join_requests(&core, &j).await.unwrap_or_default()) }, move |app, list| {
                app.admin.busy.remove(&key);
                app.admin.requests.insert(j2, (Instant::now(), list));
            });
        }
        let list = self.admin.requests.get(jid).map(|r| r.1.clone()).unwrap_or_default();
        if list.is_empty() {
            return;
        }
        info_block(ui, |ui| {
            hrow(ui, |ui| {
                label(ui, &format!("{} · {}", tr("Waiting to join"), list.len()), 13.0, ACCENT());
                if list.len() > 1 {
                    farrow(ui, |ui| {
                        if btn(ui, tr("Approve all")).clicked() {
                            self.answer_requests(jid, list.iter().map(|r| r.jid.clone()).collect(), true);
                        }
                    });
                }
            });
            for r in &list {
                let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 50.0), Sense::hover());
                let mx = |x: f32| if he() { rect.left() + rect.right() - x } else { x };
                self.avatar_at(ui, Pos2::new(mx(rect.left() + 22.0), rect.center().y), 17.0, &r.name, &r.jid);
                let g = truncated(ui.painter(), &r.name, FontId::proportional(14.5), TEXT(), rect.width() - 150.0);
                let x = if he() { mx(rect.left() + 48.0) - g.size().x } else { rect.left() + 48.0 };
                ui.painter().galley(Pos2::new(x, rect.center().y - g.size().y / 2.0), g, TEXT());
                for (i, (icon, tip, color, yes)) in [(Icon::Close, "Decline", DANGER, false), (Icon::Check, "Approve", ACCENT(), true)].into_iter().enumerate() {
                    let b = Rect::from_center_size(Pos2::new(mx(rect.right() - 20.0 - i as f32 * 42.0), rect.center().y), Vec2::splat(34.0));
                    let resp = ui.interact(b, uid(("joinreq", &r.jid, yes)), Sense::click());
                    ui.painter().circle_filled(b.center(), 17.0, if resp.hovered() { HOVER() } else { RAISED() });
                    paint_icon(ui.painter(), icon, b.shrink(9.0), color);
                    if resp.tip(tr(tip)).clicked() {
                        self.answer_requests(jid, vec![r.jid.clone()], yes);
                    }
                }
            }
        });
    }

    fn answer_requests(&mut self, jid: &str, people: Vec<String>, let_in: bool) {
        let (core, j) = (self.core.clone(), jid.to_string());
        self.task(async move { core.wa.answer_join_requests(&j, &people, let_in).await.map(|_| (j, people)) }, move |app, (j, people): (String, Vec<String>)| {
            if let Some(r) = app.admin.requests.get_mut(&j) {
                r.1.retain(|x| !people.contains(&x.jid));
            }
            if let_in {
                app.load_group(&j, true);
            }
            app.notify(if let_in { tr("Approved") } else { tr("Declined") });
        });
    }

    /// Messages that members reported to the admins; click one to see it in the chat.
    pub(super) fn reports_block(&mut self, ui: &mut egui::Ui, jid: &str) {
        let key = format!("rep|{jid}");
        if self.admin_due(key.clone(), self.admin.reports.get(jid).map(|r| r.0)) {
            let (core, j) = (self.core.clone(), jid.to_string());
            let j2 = j.clone();
            self.task(async move { Ok(core.wa.reported_messages(&core, &j).await.unwrap_or_default()) }, move |app, list| {
                app.admin.busy.remove(&key);
                app.admin.reports.insert(j2, (Instant::now(), list));
            });
        }
        let list = self.admin.reports.get(jid).map(|r| r.1.clone()).unwrap_or_default();
        if list.is_empty() {
            return;
        }
        info_block(ui, |ui| {
            label(ui, &format!("{} · {}", tr("Reported to admins"), list.len()), 13.0, DANGER);
            for r in &list {
                let msg = self.core.store.find_message(jid, &r.message_id).ok().flatten();
                let text = match &msg {
                    Some(m) if m.from_me => format!("{}: {}", tr("You"), m.text),
                    Some(m) => format!("{}: {}", self.core.person(&m.sender).title(), m.text),
                    None => tr("A message that isn't on this computer").to_string(),
                };
                let text: String = text.replace('\n', " ").chars().take(70).collect();
                let resp = list_link(ui, &text).tip(format!("{} {}", tr("Reported by"), r.by.join(", ")));
                if resp.clicked() && msg.is_some() {
                    self.jump_to = Some(r.message_id.clone());
                }
            }
        });
    }

    /// Your own tag in this group, shown next to your name there.
    pub(super) fn my_label_row(&mut self, ui: &mut egui::Ui, jid: &str, mine: &str) {
        hrow(ui, |ui| {
            label(ui, tr("Your tag in this group"), 13.0, MUTED());
            farrow(ui, |ui| {
                if btn(ui, if mine.is_empty() { tr("Add") } else { tr("Edit") }).clicked() {
                    self.dialog = Some(Dialog::EditText { title: "Your tag in this group", field: EditField::MyLabel(jid.into()), value: mine.to_string(), multiline: false });
                }
            });
        });
        if !mine.is_empty() {
            para(ui, mine, 14.5, TEXT());
        }
        ui.add_space(6.0);
    }

    // ------------------------------------------------------------ channels you run

    pub(super) fn channel_admin_block(&mut self, ui: &mut egui::Ui, c: &crate::features::Channel) {
        label(ui, tr("Manage channel"), 13.0, MUTED());
        if list_link(ui, &format!("✏  {}", tr("Edit name"))).clicked() {
            self.dialog = Some(Dialog::EditText { title: "Channel name", field: EditField::ChannelName(c.jid.clone()), value: c.name.clone(), multiline: false });
        }
        if list_link(ui, &format!("📝  {}", tr("Edit description"))).clicked() {
            self.dialog = Some(Dialog::EditText { title: "Description", field: EditField::ChannelDescription(c.jid.clone()), value: c.description.clone(), multiline: true });
        }
        match self.admin.followers.get(&c.jid).cloned() {
            None => {
                if list_link(ui, &format!("👥  {}", tr("See followers"))).clicked() && self.admin.busy.insert(format!("fol|{}", c.jid)) {
                    let (core, j) = (self.core.clone(), c.jid.clone());
                    self.task(async move { Ok((core.wa.channel_followers(&core, &j).await.map_err(|e| e.to_string()), j)) }, |app, (res, j): (Result<Vec<Follower>, String>, String)| {
                        app.admin.busy.remove(&format!("fol|{j}"));
                        match res {
                            Ok(l) => drop(app.admin.followers.insert(j, l)),
                            Err(e) => app.toast = Some((e, DANGER, Instant::now())),
                        }
                    });
                }
            }
            Some(list) => {
                ui.add_space(6.0);
                label(ui, &format!("{} · {}", tr("Followers"), list.len()), 13.0, MUTED());
                if list.is_empty() {
                    label(ui, tr("No followers yet"), 13.5, MUTED());
                }
                for f in &list {
                    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 44.0), Sense::hover());
                    let mx = |x: f32| if he() { rect.left() + rect.right() - x } else { x };
                    self.avatar_at(ui, Pos2::new(mx(rect.left() + 18.0), rect.center().y), 15.0, &f.name, &f.jid);
                    let g = truncated(ui.painter(), &f.name, FontId::proportional(14.0), TEXT(), rect.width() - 130.0);
                    let x = if he() { mx(rect.left() + 42.0) - g.size().x } else { rect.left() + 42.0 };
                    ui.painter().galley(Pos2::new(x, rect.center().y - g.size().y / 2.0), g, TEXT());
                    let role = match f.role.as_str() {
                        "owner" => tr("Owner"),
                        "admin" => tr("Admin"),
                        _ => continue,
                    };
                    let t = line_galley(ui.painter(), role, FontId::proportional(11.5), ACCENT());
                    let x = if he() { rect.left() + 8.0 } else { rect.right() - 8.0 - t.size().x };
                    ui.painter().galley(Pos2::new(x, rect.center().y - t.size().y / 2.0), t, ACCENT());
                }
            }
        }
        if c.role == "owner" {
            ui.add_space(8.0);
            if danger_btn(ui, tr("Delete channel")).clicked() {
                self.confirm = Some(Confirm::DeleteChannel(c.jid.clone(), c.name.clone()));
            }
        }
        ui.add_space(12.0);
    }

    // ------------------------------------------------------------ About

    /// The About editor: an emoji, a line (or a ready-made one) and how long it stays.
    /// Returns whether the dialog stays open.
    pub(super) fn about_dialog(&mut self, ui: &mut egui::Ui, text: &mut String, emoji: &mut String, secs: &mut u64) -> bool {
        let mut keep = true;
        label(ui, tr("About"), 18.0, TEXT());
        ui.add_space(10.0);
        text_field(ui, text, tr("Say something about yourself"), uid("about_text"));
        ui.add_space(8.0);
        wrap_row(ui, |ui| {
            for e in ABOUT_EMOJI {
                if chip(ui, if e.is_empty() { tr("No emoji") } else { e }, emoji == e).clicked() {
                    *emoji = e.to_string();
                }
            }
        });
        ui.add_space(10.0);
        wrap_row(ui, |ui| {
            for a in ABOUTS {
                if chip(ui, tr(a), text == tr(a)).clicked() {
                    *text = tr(a).to_string();
                }
            }
        });
        ui.add_space(12.0);
        label(ui, tr("Show it for"), 13.0, MUTED());
        ui.add_space(4.0);
        wrap_row(ui, |ui| {
            for (s, t) in ABOUT_FOR {
                if chip(ui, tr(t), *secs == s).clicked() {
                    *secs = s;
                }
            }
        });
        ui.add_space(14.0);
        farrow(ui, |ui| {
            if primary_button(ui, tr("Save")).clicked() {
                let (core, t, e, s) = (self.core.clone(), text.clone(), emoji.clone(), *secs);
                self.task(async move { core.wa.set_about_for(&core, &t, &e, s).await }, |app, _| {
                    app.profile_loaded = false;
                    app.notify(tr("Saved"));
                });
                keep = false;
            }
            if btn(ui, tr("Cancel")).clicked() {
                keep = false;
            }
        });
        keep
    }
}
