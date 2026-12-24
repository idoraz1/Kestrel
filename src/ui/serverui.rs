//! The "Always on" tab: a server that keeps your flows running while this PC is off.
//! The work is in `link.rs` (talking to it) and `fly.rs` (making one).

use super::extra::{secret_field, text_field, wrap_row};
use super::*;
use crate::{fly, link};

pub(super) const TAB: usize = 6;
const GUIDE: &str = "https://github.com/idoraz1/Kestrel/blob/main/docs/SERVER.md";

#[derive(Default)]
pub(super) struct ServerUi {
    fly_token: String,
    password: String,
    place: usize,
    address: String,
    own_password: String,
    code: String,
    phone: String,
    /// The code to type on the phone, or why there's none.
    phone_code: Option<Result<String, String>>,
    /// A password for this PC's own web page.
    page_password: String,
    /// Asked twice: "disconnect", "remove", "anyway".
    sure: Option<&'static str>,
}

fn hidden(ui: &mut egui::Ui, value: &mut String, hint: &str) {
    secret_field(ui, value, hint, f32::INFINITY);
}

fn step(ui: &mut egui::Ui, n: u32, text: &str) {
    ui.add_space(8.0);
    para(ui, &format!("{n}. {text}"), 14.0, TEXT());
    ui.add_space(4.0);
}

impl KestrelApp {
    /// One line under the AI tabs while the server has the flows.
    pub(super) fn server_line(&mut self, ui: &mut egui::Ui) {
        if self.ai.tab == TAB || self.core.runs_here() {
            return;
        }
        let st = link::state();
        let (t, c) = if st.trouble.is_empty() { (tr("These run on your always-on server, also when this PC is off."), MUTED()) } else { (tr("Your always-on server can't be reached from here right now."), DANGER) };
        hrow(ui, |ui| {
            para(ui, t, 13.0, c);
            if btn(ui, tr("Always on")).clicked() {
                self.ai.tab = TAB;
            }
        });
        ui.add_space(12.0);
    }

    pub(super) fn server_page(&mut self, ui: &mut egui::Ui) {
        let st = link::state();
        let l = self.core.link.get().clone();
        if !st.busy.is_empty() {
            card(ui, |ui| {
                hrow(ui, |ui| {
                    ui.add(egui::Spinner::new().size(18.0));
                    para(ui, tr(&st.busy), 14.0, TEXT());
                });
            });
            ui.add_space(12.0);
        }
        if !st.trouble.is_empty() {
            card(ui, |ui| para(ui, &super::i18n::tr_any(&st.trouble), 13.5, DANGER));
            ui.add_space(12.0);
        }
        if l.url.is_empty() {
            self.server_new(ui, !st.busy.is_empty());
        } else {
            self.server_known(ui, &l, &st);
        }
        ui.add_space(24.0);
        self.own_page(ui);
    }

    /// This PC's Kestrel in a browser on this PC.
    fn own_page(&mut self, ui: &mut egui::Ui) {
        let on = !self.core.web.get().password.is_empty();
        let url = format!("http://127.0.0.1:{}/", self.core.cfg().api_port);
        section_title(ui, tr("Kestrel in a browser on this PC"));
        card(ui, |ui| {
            ui.with_layout(col_layout(), |ui| {
                para(ui, tr("The same page the server has, for the browsers on this PC. Other devices can't open it, unless you pass it on with something like Tailscale."), 13.0, MUTED());
                ui.add_space(8.0);
                if on {
                    wrap_row(ui, |ui| {
                        if btn(ui, tr("Open in a browser")).clicked() {
                            ui.ctx().open_url(egui::OpenUrl::new_tab(&url));
                        }
                        if btn(ui, tr("Turn off")).clicked() {
                            self.core.web.change(|d| *d = Default::default());
                        }
                    });
                } else {
                    hidden(ui, &mut self.server.page_password, tr("At least 10 characters"));
                    ui.add_space(6.0);
                    let ready = self.server.page_password.chars().count() >= crate::web::MIN_PASSWORD;
                    if ui.add_enabled_ui(ready, |ui| btn(ui, tr("Turn on"))).inner.clicked() {
                        match crate::web::hash_password(&std::mem::take(&mut self.server.page_password)) {
                            Ok(h) => self.core.web.change(|d| d.password = h),
                            Err(e) => self.notify(&format!("{e:#}")),
                        }
                    }
                }
            });
        });
    }

    fn server_new(&mut self, ui: &mut egui::Ui, busy: bool) {
        para(ui, tr("Flows, auto-replies and scheduled messages run on this PC, so they stop when it's off. A small server keeps them running all the time, and lets you open your chats in any browser."), 13.5, MUTED());
        ui.add_space(16.0);
        ui.add_enabled_ui(!busy, |ui| {
            section_title(ui, tr("Make a server on Fly.io"));
            card(ui, |ui| {
                ui.with_layout(col_layout(), |ui| {
                    para(ui, tr("It's yours, in your own Fly.io account. A server this small uses about $3.90 a month, and Fly.io gives $5 a month for free. They want a card on file. Past $5 in a month they charge for that whole month."), 13.0, MUTED());
                    step(ui, 1, tr("Make an account and add a card."));
                    if btn(ui, tr("Open Fly.io")).clicked() {
                        ui.ctx().open_url(egui::OpenUrl::new_tab("https://fly.io/app/sign-up"));
                    }
                    step(ui, 2, tr("Make an organization token and paste it here. Kestrel uses it once and doesn't keep it."));
                    if btn(ui, tr("Open the tokens page")).clicked() {
                        ui.ctx().open_url(egui::OpenUrl::new_tab("https://fly.io/tokens"));
                    }
                    ui.add_space(6.0);
                    hidden(ui, &mut self.server.fly_token, tr("Fly.io token"));
                    step(ui, 3, tr("Choose a password. You sign in with it on your phone or in a browser, so keep it somewhere safe."));
                    if self.server.password.is_empty() {
                        self.server.password = fly::new_password();
                    }
                    text_field(ui, &mut self.server.password, tr("At least 10 characters"), uid("serverpass"));
                    ui.add_space(4.0);
                    if btn(ui, tr("Copy password")).clicked() {
                        ui.ctx().copy_text(self.server.password.clone());
                        self.notify(tr("Copied"));
                    }
                    step(ui, 4, tr("Where should it be? The first is the cheapest."));
                    wrap_row(ui, |ui| {
                        for (i, (_, name)) in fly::PLACES.iter().enumerate() {
                            if chip(ui, tr(name), self.server.place == i).clicked() {
                                self.server.place = i;
                            }
                        }
                    });
                    ui.add_space(14.0);
                    let ready = !self.server.fly_token.trim().is_empty() && self.server.password.chars().count() >= crate::web::MIN_PASSWORD;
                    if ui.add_enabled_ui(ready, |ui| primary_button(ui, tr("Make my server"))).inner.clicked() {
                        let token = std::mem::take(&mut self.server.fly_token);
                        let (pass, place) = (self.server.password.clone(), fly::PLACES[self.server.place].0);
                        link::work(&self.core, "Making a place for it on Fly.io…", move |core| fly::make(core, &token, place, &pass, false));
                    }
                });
            });
            ui.add_space(20.0);
            section_title(ui, tr("Use a server you already have"));
            card(ui, |ui| {
                ui.with_layout(col_layout(), |ui| {
                    para(ui, tr("Any computer that's always on works: a Raspberry Pi, an old laptop, or a free machine in the cloud."), 13.0, MUTED());
                    ui.add_space(6.0);
                    if btn(ui, tr("How to set one up")).clicked() {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(GUIDE));
                    }
                    ui.add_space(8.0);
                    text_field(ui, &mut self.server.address, tr("Address, like https://my-server.com"), uid("serveraddr"));
                    ui.add_space(6.0);
                    hidden(ui, &mut self.server.own_password, tr("Password"));
                    ui.add_space(6.0);
                    text_field(ui, &mut self.server.code, tr("Setup code from its log (only the first time)"), uid("servercode"));
                    ui.add_space(10.0);
                    let ready = !self.server.address.trim().is_empty() && !self.server.own_password.is_empty();
                    if ui.add_enabled_ui(ready, |ui| primary_button(ui, tr("Connect"))).inner.clicked() {
                        let (a, p, c) = (self.server.address.clone(), std::mem::take(&mut self.server.own_password), std::mem::take(&mut self.server.code));
                        link::work(&self.core, "Connecting this PC to it…", move |core| link::connect(core, &a, &p, &c, false));
                    }
                });
            });
        });
    }

    fn server_known(&mut self, ui: &mut egui::Ui, l: &crate::sync::Link, st: &link::State) {
        let here = self.core.runs_here();
        let linked = st.connection["state"] == "connected";
        let busy = !st.busy.is_empty();

        card(ui, |ui| {
            hrow(ui, |ui| {
                ui.with_layout(col_layout(), |ui| {
                    label(ui, l.url.trim_start_matches("https://"), 15.0, TEXT());
                    let what = match (st.reached, linked) {
                        (None, _) => tr("Connecting…"),
                        (Some(_), true) => tr("Connected to WhatsApp"),
                        (Some(_), false) => tr("Not linked to WhatsApp yet"),
                    };
                    label(ui, what, 12.5, MUTED());
                });
                farrow(ui, |ui| {
                    if btn(ui, tr("Open in a browser")).clicked() {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(&l.url));
                    }
                });
            });
        });
        ui.add_space(16.0);

        if st.reached.is_some() && !linked {
            section_title(ui, tr("Link it to your WhatsApp"));
            card(ui, |ui| self.server_link(ui, st));
            ui.add_space(16.0);
        }

        section_title(ui, tr("Where flows, auto-replies and scheduled messages run"));
        let mut go: Option<bool> = None;
        ui.columns(2, |cols| {
            let order = if he() { [1, 0] } else { [0, 1] };
            if mode_card(&mut cols[order[0]], tr("On this PC"), tr("They stop when this PC is off or asleep."), here).clicked() && !here {
                go = Some(false);
            }
            if mode_card(&mut cols[order[1]], tr("On the server"), tr("Always on. This PC shows what they do, and you change them here as before."), !here).clicked() && here {
                go = Some(true);
            }
        });
        match go.filter(|_| !busy) {
            Some(true) if !linked => self.notify(tr("Link the server to your WhatsApp first")),
            Some(true) => link::work(&self.core, "Handing over…", |core| link::hand_over(core)),
            Some(false) => link::work(&self.core, "Taking them back…", |core| link::take_back(core, false)),
            None => {}
        }
        if !here && !st.trouble.is_empty() {
            ui.add_space(8.0);
            para(ui, tr("If the server is really gone, run them here again. If it's only unreachable from this PC, both would answer people."), 13.0, MUTED());
            ui.add_space(4.0);
            if self.sure(ui, "anyway", tr("Run them here anyway")) {
                link::work(&self.core, "Taking them back…", |core| link::take_back(core, true));
            }
        }
        ui.add_space(16.0);

        card(ui, |ui| {
            ui.with_layout(col_layout(), |ui| {
                let mut key = l.key;
                if toggle_row(ui, tr("Let the server use my Claude key, for AI replies"), &mut key) && !busy {
                    link::work(&self.core, "Telling the server…", move |core| link::use_key(core, key));
                }
                if self.core.cfg().ai_api_key.is_empty() {
                    para(ui, tr("No key is saved in Kestrel. Add one on the Claude tab first: a server can't use this PC's sign-in."), 12.5, MUTED());
                }
            });
        });
        ui.add_space(16.0);

        section_title(ui, tr("The server itself"));
        card(ui, |ui| {
            ui.with_layout(col_layout(), |ui| {
                if !st.version.is_empty() {
                    para(ui, &format!("{} {}  ·  {} {}", tr("Server"), st.version, tr("This PC"), crate::update::VERSION), 13.0, MUTED());
                    ui.add_space(6.0);
                }
                if l.fly_app.is_empty() {
                    if btn(ui, tr("How to update it")).clicked() {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(format!("{GUIDE}#updating")));
                    }
                } else {
                    para(ui, tr("To update or remove it, paste a Fly.io token again. Kestrel didn't keep the first one."), 13.0, MUTED());
                    ui.add_space(6.0);
                    hidden(ui, &mut self.server.fly_token, tr("Fly.io token"));
                    ui.add_space(6.0);
                    ui.add_enabled_ui(!busy && !self.server.fly_token.trim().is_empty(), |ui| {
                        wrap_row(ui, |ui| {
                            if btn(ui, tr("Update the server")).clicked() {
                                let t = std::mem::take(&mut self.server.fly_token);
                                link::work(&self.core, "Updating the server…", move |core| fly::update(core, &t));
                            }
                            if self.sure(ui, "remove", tr("Delete the server")) {
                                let t = std::mem::take(&mut self.server.fly_token);
                                link::work(&self.core, "Removing the server…", move |core| fly::remove(core, &t));
                            }
                        });
                    });
                }
                ui.add_space(12.0);
                para(ui, tr("Disconnecting brings the flows back to this PC. The server stays on, linked to your WhatsApp, until you delete it or unlink it on your phone."), 13.0, MUTED());
                ui.add_space(4.0);
                if self.sure(ui, "disconnect", tr("Disconnect")) && !busy {
                    link::work(&self.core, "Disconnecting…", |core| link::disconnect(core, false));
                }
            });
        });
    }

    /// Its QR code, or a code to type on the phone.
    fn server_link(&mut self, ui: &mut egui::Ui, st: &link::State) {
        ui.with_layout(col_layout(), |ui| {
            para(ui, tr("The server is one more linked device. On your phone: WhatsApp, Linked devices, Link a device, and scan this."), 13.5, TEXT());
            ui.add_space(10.0);
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(232.0), Sense::hover());
            let p = ui.painter();
            p.rect_filled(rect, 12, Color32::WHITE);
            let (n, bits) = (st.connection["size"].as_u64().unwrap_or(0) as usize, st.connection["bits"].as_str().unwrap_or(""));
            if n > 0 && bits.len() == n * n {
                let inner = rect.shrink(14.0);
                let cell = inner.width() / n as f32;
                for (i, _) in bits.bytes().enumerate().filter(|(_, b)| *b == b'1') {
                    let min = inner.min + Vec2::new((i % n) as f32 * cell, (i / n) as f32 * cell);
                    p.rect_filled(Rect::from_min_size(min, Vec2::splat(cell + 0.4)), 0, Color32::BLACK);
                }
            } else {
                let g = line_galley(p, tr("Connecting…"), FontId::proportional(15.0), Color32::from_gray(110));
                p.galley(rect.center() - g.size() / 2.0, g, Color32::from_gray(110));
            }
            ui.add_space(12.0);
            para(ui, tr("Or link with your phone number: get a code here and type it on the phone."), 13.0, MUTED());
            ui.add_space(4.0);
            text_field(ui, &mut self.server.phone, tr("Phone number with country code"), uid("serverphone"));
            ui.add_space(6.0);
            if btn(ui, tr("Get a code")).clicked() && !self.server.phone.trim().is_empty() {
                let (core, phone) = (self.core.clone(), self.server.phone.clone());
                self.server.phone_code = None;
                self.task(async move { Ok(tokio::task::spawn_blocking(move || link::phone_code(&core, &phone).map_err(|e| format!("{e:#}"))).await?) }, |app, r| app.server.phone_code = Some(r));
            }
            match &self.server.phone_code {
                Some(Ok(code)) => {
                    ui.add_space(6.0);
                    ui.add(egui::Label::new(RichText::new(code).monospace().size(26.0).color(TEXT())));
                }
                Some(Err(e)) => para_(ui, &super::i18n::tr_any(e)),
                None => {}
            }
        });
    }

    /// A button that asks once more before it does it.
    fn sure(&mut self, ui: &mut egui::Ui, what: &'static str, text: &str) -> bool {
        if self.server.sure != Some(what) {
            if danger_btn(ui, text).clicked() {
                self.server.sure = Some(what);
            }
            return false;
        }
        let mut yes = false;
        wrap_row(ui, |ui| {
            if danger_btn(ui, tr("Yes, do it")).clicked() {
                (yes, self.server.sure) = (true, None);
            }
            if btn(ui, tr("Cancel")).clicked() {
                self.server.sure = None;
            }
        });
        yes
    }
}

fn para_(ui: &mut egui::Ui, t: &str) {
    ui.add_space(6.0);
    para(ui, t, 13.0, DANGER);
}
