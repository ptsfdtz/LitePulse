mod general;
mod layout;
mod scenes;
#[cfg(all(windows, target_arch = "x86_64"))]
mod sensors;

use super::*;
pub(crate) use layout::ModuleList;

fn count_badge(x: f32, y: f32, count: usize) -> Div {
    box_at(x, y, 28., 22.)
        .rounded(unit(7.))
        .bg(rgb(HOVER))
        .child(row_center(0., 0., 28., 22., count.to_string(), 13., INK))
}

fn edit(control: Div, change: Edit, cx: &mut Context<Widget>) -> Div {
    control.cursor_pointer().on_mouse_down(
        MouseButton::Left,
        cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            this.edit = Some(change);
            send(30);
        }),
    )
}

impl Widget {
    fn switch_settings(&mut self, page: SettingsPage) {
        let page = if page == SettingsPage::Layout && self.desk.borrow().smart.enabled {
            SettingsPage::Scene(self.desk.borrow().smart.active)
        } else {
            page
        };
        if self.settings_page == page {
            return;
        }
        if self.settings_page.tab() == page.tab() {
            self.motion.enter_page(page != page.tab());
        }
        self.settings_page = page;
        request_frame();
    }

    pub(super) fn options(&self, mut root: Div, d: &Desk, cx: &mut Context<Self>) -> Div {
        let tab = self.motion.v[SETTINGS_TAB];
        root = root
            .child(
                box_at(299., 11., 211., 30.)
                    .rounded(unit(9.))
                    .bg(rgb(CONTROL)),
            )
            .child(
                box_at(299. + 108. * tab, 11., 103., 30.)
                    .rounded(unit(9.))
                    .bg(rgb(SELECTED)),
            );
        for (i, title) in [tr("排版", "Layout"), tr("设置", "Settings")]
            .into_iter()
            .enumerate()
        {
            let page = if i == 1 {
                SettingsPage::General
            } else {
                SettingsPage::Layout
            };
            let weight = if i == 1 { tab } else { 1. - tab };
            root = root.child(
                row_center(
                    299. + i as f32 * 108.,
                    11.,
                    103.,
                    30.,
                    title,
                    13.,
                    blend(INK, SKY, weight),
                )
                .rounded(unit(9.))
                .cursor_pointer()
                .hover(|s| s.bg(rgba(0xffffff0a)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, _| {
                        this.switch_settings(page);
                    }),
                ),
            );
        }
        root = root
            .child(
                button(610., 11., 96., tr("查看概览", "Overview"), false)
                    .on_mouse_down(MouseButton::Left, |_, _, _| send(OPEN_DETAILS)),
            )
            .child(
                button(716., 11., 78., tr("完成", "Done"), true)
                    .on_mouse_down(MouseButton::Left, |_, _, _| send(25)),
            );
        let body = self.page_body();
        match self.settings_page {
            SettingsPage::Layout | SettingsPage::Scene(_) => self.layout_panel(root, body, d, cx),
            SettingsPage::General => root.child(self.general_panel(body, d, cx)),
            SettingsPage::Smart => root.child(self.smart_panel(body, d, cx)),
            SettingsPage::Rules => root.child(body.child(scenes::rules(d, cx))),
            #[cfg(all(windows, target_arch = "x86_64"))]
            SettingsPage::Fans => root.child(body.child(sensors::fan_panel(d.test, cx))),
        }
    }
}

#[test]
fn tab_motion_can_reverse_and_stops_requesting_frames() {
    let d = Desk::new(true);
    let mut motion = Motion::new(&d);
    assert!(!motion.update(&d, false, false, 0.016));
    assert!(motion.update(&d, false, true, 0.04));
    let first = motion.v[SETTINGS_TAB];
    assert!(first > 0. && first < 0.2);
    motion.update(&d, false, true, 0.016);
    assert!(motion.v[SETTINGS_TAB] > first);
    motion.enter_page(false);
    for _ in 0..18 {
        motion.update(&d, false, false, 0.016);
        assert!((0.0..=1.0).contains(&motion.v[SETTINGS_TAB]));
    }
    assert_eq!(motion.v[SETTINGS_TAB], 0.);
    assert_eq!(motion.v[PAGE], 0.);
    assert!(!motion.update(&d, false, false, 0.016));
}
