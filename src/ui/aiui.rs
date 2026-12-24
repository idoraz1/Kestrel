//! Claude in the UI (chat summary, catch-up, reply suggestions, translate,
//! rewrite the draft) and the Automations page (auto-replies, AI replies,
//! scheduled messages).

use super::*;
use super::extra::{fixed_child, secret_field, text_field, wrap_row};
use crate::automation::{Rule, Scheduled};

#[derive(Default)]
pub(super) struct AiState {
    /// What Claude is working on right now (shown as a spinner line).
    pub busy: Option<&'static str>,
    pub result: Option<AiResult>,
    /// Translations shown under messages, by "chat|id".
    pub translations: HashMap<String, String>,
    /// The draft before the last AI rewrite (for Undo).
    pub undo: Option<String>,
    /// The rule being edited on the Automations page.
    pub rule_edit: Option<Rule>,
    pub keywords_text: String,
    /// AI page tab: 0 auto-replies, 1 scheduled, 2 Claude settings, 3 flows, 4 quick replies
    /// and message boxes, 5 the board and reminders, 6 the always-on server.
    pub tab: usize,
}

pub(super) enum AiResult {
    Text { title: String, text: String },
    Replies(Vec<String>),
    Error(String),
}

type AiOut<T> = std::result::Result<T, String>;

impl KestrelApp {
    fn ai_run<T: Send + 'static>(
        &mut self,
        what: &'static str,
        fut: impl std::future::Future<Output = anyhow::Result<T>> + Send + 'static,
        done: impl FnOnce(&mut KestrelApp, T) + Send + 'static,
    ) {
        self.ai.busy = Some(what);
        self.task(async move { Ok::<AiOut<T>, anyhow::Error>(fut.await.map_err(|e| e.to_string())) }, move |app, r: AiOut<T>| {
            app.ai.busy = None;
            match r {
                Ok(v) => done(app, v),
                Err(e) => app.ai.result = Some(AiResult::Error(e)),
            }
        });
    }

    /// Items for the ✨ button in the chat header.
    pub(super) fn ai_chat_menu(&mut self, ui: &mut egui::Ui, jid: &str, name: &str) {
        ui.set_min_width(230.0);
        let unread = self.chats.iter().find(|c| c.jid == jid).map(|c| c.unread).unwrap_or(0);
        if btn(ui, tr("Summarize this chat")).clicked() {
            self.ai_summarize(jid, name, false);
            ui.close();
        }
        if unread > 0 && btn(ui, &format!("{} ({unread})", tr("Catch me up on unread"))).clicked() {
            self.ai_summarize(jid, name, true);
            ui.close();
        }
        if btn(ui, tr("Suggest replies")).clicked() {
            self.ai_suggest(jid, name);
            ui.close();
        }
        ui.separator();
        if btn(ui, tr("Auto-replies…")).clicked() {
            self.view = View::Automations;
            self.ai.tab = 0;
            ui.close();
        }
    }

    fn ai_summarize(&mut self, jid: &str, name: &str, unread_only: bool) {
        self.right = Right::Ai;
        let unread = self.chats.iter().find(|c| c.jid == jid).map(|c| c.unread.max(0) as usize).unwrap_or(0);
        let n = if unread_only { unread.clamp(1, 300) + 10 } else { 300 };
        let msgs = self.core.store.messages(jid, n, None).unwrap_or_default();
        let (core, name2, lang) = (self.core.clone(), name.to_string(), self.core.cfg().language);
        let title = if unread_only { tr("Catch up") } else { tr("Summary") }.to_string();
        self.ai_run("summary", async move { crate::ai::summarize(&core, &name2, msgs, &lang).await }, move |app, text| {
            app.ai.result = Some(AiResult::Text { title, text });
        });
    }

    /// Ask Claude for answers; they show as boxes above the message box.
    fn ai_suggest(&mut self, jid: &str, name: &str) {
        let msgs = self.core.store.messages(jid, 30, None).unwrap_or_default();
        let (core, name2) = (self.core.clone(), name.to_string());
        let chat = jid.to_string();
        self.task(async move { crate::ai::suggest_replies(&core, &name2, msgs).await }, move |app, v| {
            app.small.replies = Some((chat, v));
            app.ai.busy = None;
        });
        self.notify(tr("Claude is writing suggestions…"));
    }

    pub(super) fn ai_translate(&mut self, m: &Message) {
        let key = format!("{}|{}", m.chat_jid, m.id);
        if self.ai.translations.remove(&key).is_some() {
            return; // second click hides it
        }
        let (core, text, lang) = (self.core.clone(), m.text.clone(), self.core.cfg().language);
        self.ai_run("translate", async move { crate::ai::translate(&core, &text, &lang).await }, move |app, t| {
            app.ai.translations.insert(key, t);
        });
    }

    /// Items for the ✨ button in the composer.
    pub(super) fn ai_composer_menu(&mut self, ui: &mut egui::Ui) {
        ui.set_min_width(210.0);
        if self.composer.trim().is_empty() {
            // nothing typed yet: help with the answer itself
            let (jid, name) = self.selected.clone().map(|j| (j.clone(), self.core.display_name(&j))).unwrap_or_default();
            if menu_icon(ui, Icon::Sparkle, tr("Suggest replies")).clicked() {
                self.ai_suggest(&jid, &name);
            }
            if menu_icon(ui, Icon::Bolt, tr("Quick replies")).clicked() {
                self.composer = "/".into();
                super::smallui::select(ui.ctx(), uid(COMPOSER), 1, 1);
                ui.memory_mut(|m| m.request_focus(uid(COMPOSER)));
            }
            if menu_icon(ui, Icon::Boxes, tr("Message box…")).clicked() {
                self.dialog = Some(Dialog::More(super::moreui::MoreDialog::Box(Default::default())));
            }
            ui.separator();
            label(ui, tr("Type a message first to rewrite or translate it"), 12.0, MUTED());
        } else {
            for (how, t) in [
                ("improve", "Improve writing"),
                ("fix", "Fix spelling & grammar"),
                ("shorter", "Make shorter"),
                ("friendly", "Make friendlier"),
                ("formal", "Make more formal"),
                ("en", "Translate to English"),
                ("he", "Translate to Hebrew"),
            ] {
                if btn(ui, tr(t)).clicked() {
                    let (core, draft) = (self.core.clone(), self.composer.clone());
                    self.ai_run("rewrite", async move { crate::ai::rewrite(&core, &draft, how).await }, move |app, text| {
                        app.ai.undo = Some(std::mem::replace(&mut app.composer, text));
                    });
                    ui.close();
                }
            }
        }
        if self.ai.undo.is_some() {
            ui.separator();
            if btn(ui, tr("Undo AI change")).clicked() {
                if let Some(u) = self.ai.undo.take() {
                    self.composer = u;
                }
                ui.close();
            }
        }
    }

    /// The translation under a message, if one was asked for.
    pub(super) fn translation_of(&self, m: &Message) -> Option<&String> {
        self.ai.translations.get(&format!("{}|{}", m.chat_jid, m.id))
    }

    /// Right-hand panel with Claude's answer.
    pub(super) fn ai_panel(&mut self, ui: &mut egui::Ui) {
        super::extra::beside(ui, "aipanel", 340.0).show(ui, |ui| {
            let ui = &mut fixed_child(ui);
            Frame::new().inner_margin(Margin::symmetric(16, 12)).show(ui, |ui| {
                hrow(ui, |ui| {
                    if icon_button(ui, Icon::Close, tr("Close")).clicked() {
                        self.right = Right::None;
                    }
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
                    paint_icon(ui.painter(), Icon::Sparkle, r, ACCENT());
                    label(ui, tr("AI assistant"), 16.0, TEXT());
                });
            });
            let mut put: Option<String> = None;
            ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                Frame::new().inner_margin(Margin::symmetric(16, 4)).show(ui, |ui| {
                    ui.with_layout(col_layout(), |ui| {
                        if let Some(what) = self.ai.busy {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                let t = match what {
                                    "summary" => tr("Reading the chat…"),
                                    "replies" => tr("Writing suggestions…"),
                                    _ => tr("Working…"),
                                };
                                label(ui, t, 13.5, MUTED());
                            });
                            ui.add_space(10.0);
                        }
                        match &self.ai.result {
                            Some(AiResult::Text { title, text }) => {
                                label(ui, title, 14.0, ACCENT());
                                ui.add_space(6.0);
                                para(ui, text, 14.0, TEXT());
                                ui.add_space(10.0);
                                if btn(ui, tr("Copy")).clicked() {
                                    self.copy_later = Some(text.clone());
                                }
                            }
                            Some(AiResult::Replies(v)) => {
                                label(ui, tr("Click a reply to put it in the message box"), 13.0, MUTED());
                                ui.add_space(8.0);
                                for r in v {
                                    let resp = Frame::new()
                                        .fill(MINE())
                                        .corner_radius(10)
                                        .inner_margin(Margin::symmetric(12, 8))
                                        .show(ui, |ui| {
                                            ui.set_width(ui.available_width());
                                            para(ui, r, 14.0, TEXT());
                                        })
                                        .response
                                        .interact(Sense::click())
                                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                                    if resp.clicked() {
                                        put = Some(r.clone());
                                    }
                                    ui.add_space(6.0);
                                }
                            }
                            Some(AiResult::Error(e)) => {
                                para(ui, &i18n::tr_any(e), 13.5, DANGER);
                                ui.add_space(8.0);
                                if btn(ui, tr("AI settings")).clicked() {
                                    self.view = View::Automations;
                                    self.ai.tab = 2;
                                }
                            }
                            None if self.ai.busy.is_none() => {
                                para(ui, tr("Ask Claude to summarize this chat, catch you up, or suggest replies. Use ✨ next to the message box to rewrite or translate what you type."), 13.5, MUTED());
                            }
                            None => {}
                        }
                        ui.add_space(14.0);
                        ui.separator();
                        ui.add_space(6.0);
                        self.chat_auto_reply(ui);
                        ui.add_space(14.0);
                        para(ui, tr("Only what you ask about is sent to Claude (Anthropic)."), 11.5, MUTED());
                    });
                });
            });
            if let Some(t) = put {
                self.composer = t;
                ui.memory_mut(|m| m.request_focus(uid(COMPOSER)));
            }
        });
    }

    /// The AI page header: title and tabs (auto-replies, scheduled, Claude, agents & API).
    pub(super) fn ai_tabs(&mut self, ui: &mut egui::Ui) {
        label(ui, tr("AI"), 26.0, TEXT());
        para(ui, tr("Flows, quick replies, your board, automatic replies and Claude. AI agents (MCP, API) have their own page: the robot button on the left."), 13.5, MUTED());
        ui.add_space(12.0);
        let rules_on = self.core.cfg().automations.iter().filter(|r| r.enabled).count();
        let n = |t: &str, k: usize| if k > 0 { format!("{t}  {k}") } else { t.to_string() };
        let (quick, due) = {
            let d = self.core.desk.get();
            (d.quick.len() + d.boxes.len(), d.reminders.len())
        };
        let tabs = [
            (3, n(tr("Flows"), self.core.flows.get().flows.iter().filter(|f| f.enabled).count())),
            (4, n(tr("Quick replies"), quick)),
            (5, n(tr("Board & reminders"), due)),
            (0, n(tr("Auto-replies"), rules_on)),
            (1, n(tr("Scheduled"), self.core.cfg().scheduled.len())),
            (2, tr("Claude").to_string()),
            (super::serverui::TAB, tr("Always on").to_string()),
        ];
        wrap_row(ui, |ui| {
            for (i, t) in tabs {
                if chip(ui, &t, self.ai.tab == i).clicked() {
                    self.ai.tab = i;
                }
            }
        });
        ui.add_space(22.0);
        self.server_line(ui);
    }

    /// In the chat's AI panel: let Claude answer this one chat while you're away.
    fn chat_auto_reply(&mut self, ui: &mut egui::Ui) {
        let Some(jid) = self.selected.clone() else { return };
        let cfg = self.core.cfg();
        let existing = cfg.automations.iter().find(|r| r.scope == "chats" && r.chats.len() == 1 && r.chats[0] == jid && r.action == "ai").cloned();
        label(ui, tr("Auto-reply"), 14.0, TEXT());
        let mut on = existing.as_ref().is_some_and(|r| r.enabled);
        if toggle_row(ui, tr("Claude answers this chat while I'm away"), &mut on) {
            match &existing {
                Some(r) => {
                    let id = r.id;
                    self.core.update_config(|c| c.automations.iter_mut().filter(|x| x.id == id).for_each(|x| x.enabled = on));
                }
                None => {
                    let mut r = template("ai");
                    r.id = crate::automation::next_id();
                    r.scope = "chats".into();
                    r.chats = vec![jid.clone()];
                    r.name = format!("{} · {}", tr("AI assistant"), self.core.display_name(&jid));
                    r.enabled = true;
                    self.core.update_config(|c| c.automations.push(r));
                }
            }
        }
        let note = match cfg.agent_mode {
            crate::core::AgentMode::FullControl => tr("Replies are sent right away."),
            crate::core::AgentMode::Approve => tr("Each reply waits for your approval (Agents & MCP)."),
            crate::core::AgentMode::ReadOnly => tr("Agents are read only, so nothing will be sent."),
        };
        para(ui, note, 12.0, MUTED());
        if list_link(ui, tr("Edit instructions…")).clicked() {
            self.view = View::Automations;
            self.ai.tab = 0;
            if let Some(r) = existing {
                self.ai.keywords_text = r.keywords.join(", ");
                self.ai.rule_edit = Some(r);
            }
        }
    }

    // ------------------------------------------------------------ settings

    pub(super) fn ai_settings(&mut self, ui: &mut egui::Ui) {
        let cfg = self.core.cfg();
        section_title(ui, tr("AI (Claude)"));
        card(ui, |ui| {
            ui.with_layout(col_layout(), |ui| {
                para(ui, tr("Kestrel uses Claude for summaries, reply suggestions, translation, rewriting and AI auto-replies. Paste a Claude API key from console.anthropic.com, or leave it empty to use ANTHROPIC_API_KEY or an `ant auth login` sign-in on this PC."), 13.0, MUTED());
                ui.add_space(8.0);
                let mut key = cfg.ai_api_key.clone();
                let r = secret_field(ui, &mut key, tr("API key (optional)"), f32::INFINITY);
                if r.changed() {
                    self.core.update_config(|c| c.ai_api_key = key.trim().to_string());
                }
                ui.add_space(8.0);
                wrap_row(ui, |ui| {
                    for (id, name) in crate::ai::MODELS {
                        if chip(ui, name, cfg.ai_model == id).clicked() {
                            self.core.update_config(|c| c.ai_model = id.to_string());
                        }
                    }
                });
                ui.add_space(8.0);
                hrow(ui, |ui| {
                    if btn(ui, tr("Test connection")).clicked() {
                        let core = self.core.clone();
                        self.ai_run("test", async move { crate::ai::complete(&core, "Reply with the single word OK.", "ping".into(), 50).await }, |app, _| {
                            app.toast = Some((tr("Claude is connected").to_string(), ACCENT(), Instant::now()));
                        });
                    }
                    if self.ai.busy == Some("test") {
                        ui.spinner();
                    }
                    if let Some(AiResult::Error(e)) = &self.ai.result {
                        let g = truncated(ui.painter(), e, FontId::proportional(12.5), DANGER, (ui.available_width() - 10.0).max(60.0));
                        ui.add(egui::Label::new(g));
                    }
                });
            });
        });
        ui.add_space(24.0);
    }

    // ------------------------------------------------------------ automations

    pub(super) fn automations_page(&mut self, ui: &mut egui::Ui) {
        if self.ai.tab == 3 && self.tools.flow.is_some() {
            return self.flow_editor(ui);
        }
        let cfg = self.core.cfg();
        egui::CentralPanel::no_frame().frame(Frame::new().fill(BG())).show(ui, |ui| {
            ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                // the board uses the whole width
                let wide = if self.ai.tab == 5 { f32::INFINITY } else { 760.0 };
                Frame::new().inner_margin(Margin::symmetric(40, 32)).show(ui, |ui| page(ui, wide, |ui| {
                    ui.with_layout(col_layout(), |ui| {
                        self.ai_tabs(ui);
                        match self.ai.tab {
                            3 => return self.flows_page(ui),
                            4 => return self.quick_page(ui),
                            5 => return self.board_page(ui),
                            super::serverui::TAB => return self.server_page(ui),
                            _ => {}
                        }
                        if self.ai.tab == 2 {
                            self.ai_settings(ui);
                            return;
                        }
                        if self.ai.tab == 0 {
                        para(ui, tr("Answer messages automatically: an away message, replies to keywords, or Claude writing the reply for you. They answer only new messages, at most once per chat per cooldown, and never in groups unless you choose to."), 13.5, MUTED());
                        ui.add_space(6.0);
                        let mode_note = match cfg.agent_mode {
                            crate::core::AgentMode::FullControl => tr("Agent mode is Full control: automations send right away."),
                            crate::core::AgentMode::Approve => tr("Agent mode is Approve sends: each automatic reply waits for you under Agents & MCP."),
                            crate::core::AgentMode::ReadOnly => tr("Agent mode is Read only: automations can't send. Change it under Agents."),
                        };
                        para(ui, mode_note, 12.5, if cfg.agent_mode == crate::core::AgentMode::ReadOnly { DANGER } else { MUTED() });
                        ui.add_space(18.0);

                        if self.ai.rule_edit.is_some() {
                            self.rule_editor(ui);
                            return;
                        }

                        section_title(ui, tr("Rules"));
                        if cfg.automations.is_empty() {
                            label(ui, tr("No rules yet. Start from a template:"), 13.5, MUTED());
                        }
                        let mut toggle: Option<(u64, bool)> = None;
                        let mut edit: Option<Rule> = None;
                        let mut delete: Option<u64> = None;
                        for r in &cfg.automations {
                            card(ui, |ui| {
                                hrow(ui, |ui| {
                                    let mut on = r.enabled;
                                    if ui.add(egui::Checkbox::without_text(&mut on)).changed() {
                                        toggle = Some((r.id, on));
                                    }
                                    ui.with_layout(col_layout(), |ui| {
                                        label(ui, if r.name.is_empty() { tr("Untitled rule") } else { &r.name }, 15.0, TEXT());
                                        label(ui, &rule_summary(r), 12.5, MUTED());
                                    });
                                    farrow(ui, |ui| {
                                        if btn(ui, tr("Delete")).clicked() {
                                            delete = Some(r.id);
                                        }
                                        if btn(ui, tr("Edit")).clicked() {
                                            edit = Some(r.clone());
                                        }
                                    });
                                });
                            });
                            ui.add_space(8.0);
                        }
                        if let Some((id, on)) = toggle {
                            self.core.update_config(|c| c.automations.iter_mut().filter(|r| r.id == id).for_each(|r| r.enabled = on));
                        }
                        if let Some(id) = delete {
                            self.core.update_config(|c| c.automations.retain(|r| r.id != id));
                        }
                        if let Some(r) = edit {
                            self.ai.keywords_text = r.keywords.join(", ");
                            self.ai.rule_edit = Some(r);
                        }
                        ui.add_space(6.0);
                        wrap_row(ui, |ui| {
                            for (k, t) in [("away", "+ Away message"), ("keyword", "+ Keyword reply"), ("ai", "+ AI assistant reply"), ("blank", "+ Blank rule")] {
                                if chip(ui, tr(t), false).clicked() {
                                    let r = template(k);
                                    self.ai.keywords_text = r.keywords.join(", ");
                                    self.ai.rule_edit = Some(r);
                                }
                            }
                        });
                        ui.add_space(28.0);

                        }
                        if self.ai.tab == 1 {
                        section_title(ui, tr("Scheduled messages"));
                        para(ui, tr("Right-click the send button in a chat to schedule a message."), 13.0, MUTED());
                        ui.add_space(6.0);
                        let mut cancel: Option<u64> = None;
                        let mut list = cfg.scheduled.clone();
                        list.sort_by_key(|s| s.at);
                        if list.is_empty() {
                            label(ui, tr("Nothing scheduled"), 13.5, MUTED());
                        }
                        for s in &list {
                            card(ui, |ui| {
                                hrow(ui, |ui| {
                                    ui.with_layout(col_layout(), |ui| {
                                        label(ui, &format!("{}  ·  {}", s.chat_name, full_time(s.at)), 13.0, ACCENT());
                                        let g = truncated(ui.painter(), &s.text, FontId::proportional(14.0), TEXT(), (ui.available_width() - 110.0).max(80.0));
                                        ui.add(egui::Label::new(g));
                                    });
                                    farrow(ui, |ui| {
                                        if btn(ui, tr("Cancel")).clicked() {
                                            cancel = Some(s.id);
                                        }
                                    });
                                });
                            });
                            ui.add_space(8.0);
                        }
                        if let Some(id) = cancel {
                            self.core.update_config(|c| c.scheduled.retain(|s| s.id != id));
                        }
                        }
                    });
                }));
            });
        });
    }

    fn rule_editor(&mut self, ui: &mut egui::Ui) {
        let Some(mut r) = self.ai.rule_edit.take() else { return };
        let mut done: Option<bool> = None; // Some(true) = save, Some(false) = cancel
        card(ui, |ui| {
            ui.with_layout(col_layout(), |ui| {
                label(ui, tr("Rule"), 18.0, TEXT());
                ui.add_space(8.0);
                text_field(ui, &mut r.name, tr("Name"), uid("rule_name"));
                ui.add_space(12.0);

                label(ui, tr("Answer messages in"), 13.0, MUTED());
                wrap_row(ui, |ui| {
                    for (v, t) in [("private", "Private chats"), ("all", "All chats, groups too"), ("chats", "Only chosen chats")] {
                        if chip(ui, tr(t), r.scope == v).clicked() {
                            r.scope = v.into();
                        }
                    }
                });
                if r.scope == "chats" {
                    let mut remove = None;
                    for (i, j) in r.chats.iter().enumerate() {
                        hrow(ui, |ui| {
                            label(ui, &self.core.display_name(j), 13.5, TEXT());
                            if btn(ui, "×").clicked() {
                                remove = Some(i);
                            }
                        });
                    }
                    if let Some(i) = remove {
                        r.chats.remove(i);
                    }
                    if let Some(sel) = self.selected.clone().filter(|s| !r.chats.contains(s)) {
                        if list_link(ui, &format!("+ {} {}", tr("Add the open chat:"), self.core.display_name(&sel))).clicked() {
                            r.chats.push(sel);
                        }
                    } else if r.chats.is_empty() {
                        label(ui, tr("Open a chat, then come back here to add it."), 12.5, MUTED());
                    }
                }
                ui.add_space(12.0);

                label(ui, tr("Only when the message contains (comma-separated; empty = any message)"), 13.0, MUTED());
                text_field(ui, &mut self.ai.keywords_text, tr("e.g. price, hours, address"), uid("rule_kw"));
                ui.add_space(12.0);

                label(ui, tr("When"), 13.0, MUTED());
                wrap_row(ui, |ui| {
                    for (v, t) in [("always", "Always"), ("away", "When I'm away from the PC"), ("hours", "Between hours")] {
                        if chip(ui, tr(t), r.when == v).clicked() {
                            r.when = v.into();
                        }
                    }
                });
                if r.when == "hours" {
                    hrow(ui, |ui| {
                        label(ui, tr("From"), 13.5, TEXT());
                        ui.add(egui::DragValue::new(&mut r.from_hour).range(0..=23).suffix(":00"));
                        label(ui, tr("to"), 13.5, TEXT());
                        ui.add(egui::DragValue::new(&mut r.to_hour).range(0..=23).suffix(":00"));
                    });
                }
                ui.add_space(12.0);

                label(ui, tr("Reply with"), 13.0, MUTED());
                wrap_row(ui, |ui| {
                    for (v, t) in [("reply", "Fixed text"), ("ai", "Claude writes it")] {
                        if chip(ui, tr(t), r.action == v).clicked() {
                            r.action = v.into();
                        }
                    }
                });
                let hint = if r.action == "ai" {
                    tr("Instructions for Claude, e.g. I'm a hairdresser; opening hours Sun–Thu 9–18; book via the link…")
                } else {
                    tr("Reply text. {name} becomes the sender's first name.")
                };
                let hint_g = gal(ui, hint, 14.0, MUTED());
                let id = ui.make_persistent_id("rule_text");
                let b = edit_box(ui, &mut r.text, id, Lines::Many, 14.5, |t| t.hint_text(hint_g).desired_rows(4).desired_width(f32::INFINITY).margin(Margin::symmetric(10, 8))).response();
                super::smallui::edit_menu(&b, &r.text, |_| {});
                if r.action == "ai" {
                    label(ui, tr("Claude sees the last 20 messages of that chat. It won't invent prices or promises, and skips messages that need no answer."), 12.0, MUTED());
                }
                ui.add_space(12.0);

                hrow(ui, |ui| {
                    label(ui, tr("Answer the same chat at most once every"), 13.5, TEXT());
                    ui.add(egui::DragValue::new(&mut r.cooldown_min).range(1..=1440));
                    label(ui, tr("minutes"), 13.5, TEXT());
                });
                ui.add_space(8.0);
                let mut on = r.enabled;
                if toggle_row(ui, tr("Rule is on"), &mut on) {
                    r.enabled = on;
                }
                ui.add_space(14.0);
                farrow(ui, |ui| {
                    let ok = !r.text.trim().is_empty() && (r.scope != "chats" || !r.chats.is_empty());
                    if ok && primary_button(ui, tr("Save")).clicked() {
                        done = Some(true);
                    }
                    if btn(ui, tr("Cancel")).clicked() {
                        done = Some(false);
                    }
                });
            });
        });
        match done {
            Some(true) => {
                r.keywords = self.ai.keywords_text.split(',').map(|k| k.trim().to_string()).filter(|k| !k.is_empty()).collect();
                if r.id == 0 {
                    r.id = crate::automation::next_id();
                }
                if r.name.trim().is_empty() {
                    r.name = tr("Untitled rule").to_string();
                }
                let rule = r.clone();
                self.core.update_config(move |c| match c.automations.iter_mut().find(|x| x.id == rule.id) {
                    Some(x) => *x = rule,
                    None => c.automations.push(rule),
                });
            }
            Some(false) => {}
            None => self.ai.rule_edit = Some(r),
        }
    }

    pub(super) fn schedule(&mut self, jid: &str, text: &str, at: i64) {
        let s = Scheduled { id: crate::automation::next_id(), chat: jid.to_string(), chat_name: self.core.display_name(jid), text: text.to_string(), at };
        self.core.update_config(move |c| c.scheduled.push(s));
        self.toast = Some((format!("{} {}", tr("Scheduled for"), full_time(at)), ACCENT(), Instant::now()));
    }
}

fn template(kind: &str) -> Rule {
    let mut r = Rule::default();
    match kind {
        "away" => {
            r.name = tr("Away message").into();
            r.when = "away".into();
            r.text = tr("Hi {name}, I'm away from my computer right now. I'll get back to you soon.").into();
            r.cooldown_min = 180;
        }
        "keyword" => {
            r.name = tr("Keyword reply").into();
            r.keywords = vec!["price".into(), "מחיר".into()];
            r.text = tr("Hi {name}! Here's our price list: …").into();
            r.cooldown_min = 60;
        }
        "ai" => {
            r.name = tr("AI assistant").into();
            r.action = "ai".into();
            r.when = "away".into();
            r.text = tr("I'm away. Answer friendly and short. If it's urgent, say I'll call back within the hour.").into();
            r.cooldown_min = 5;
        }
        _ => {}
    }
    r
}

fn rule_summary(r: &Rule) -> String {
    let scope = match r.scope.as_str() {
        "all" => tr("All chats"),
        "chats" => tr("Chosen chats"),
        _ => tr("Private chats"),
    };
    let when = match r.when.as_str() {
        "away" => tr("when I'm away").to_string(),
        "hours" => format!("{:02}:00–{:02}:00", r.from_hour, r.to_hour),
        _ => tr("always").to_string(),
    };
    let what = if r.action == "ai" { tr("Claude replies") } else { tr("fixed reply") };
    let kw = if r.keywords.is_empty() { String::new() } else { format!(" · \"{}\"", r.keywords.join("\", \"")) };
    format!("{scope} · {when} · {what}{kw}")
}
