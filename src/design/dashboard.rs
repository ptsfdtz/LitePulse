mod lists;
mod overview;

use super::*;

fn label(v: &str) -> &str {
    if v.is_empty() { "—" } else { v }
}

impl Widget {
    fn switch_dashboard(&mut self, page: Dashboard) {
        self.dashboard_view = page;
        self.list_scroll
            .scroll_to_item_strict(0, gpui::ScrollStrategy::Top);
        self.motion.enter_page(page != Dashboard::Overview);
        request_frame();
    }

    pub(super) fn dashboard(&self, mut root: Div, d: &Desk, cx: &mut Context<Self>) -> Div {
        let overview = self.dashboard_view == Dashboard::Overview;
        if overview {
            root = root.child(
                box_at(506., 10., 108., 32.)
                    .rounded(unit(10.))
                    .bg(rgb(CONTROL))
                    .hover(|s| s.bg(rgb(HOVER)))
                    .cursor_pointer()
                    .child(glyph(12., 7., 18., Icon::Board, SKY))
                    .child(row_center(
                        32.,
                        0.,
                        64.,
                        32.,
                        tr("传感器", "Sensors"),
                        13.,
                        INK,
                    ))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, _| {
                            this.switch_dashboard(Dashboard::Sensors);
                        }),
                    ),
            );
        }
        let switch = box_at(624., 10., 124., 32.)
            .rounded(unit(10.))
            .bg(rgb(CONTROL))
            .hover(|s| s.bg(rgb(HOVER)))
            .cursor_pointer()
            .child(glyph(
                12.,
                7.,
                18.,
                if !overview {
                    Icon::Back
                } else {
                    Icon::Processes
                },
                BLUE,
            ));
        let switch = if !overview {
            switch.child(row_center(
                33.,
                0.,
                82.,
                32.,
                tr("返回概览", "Overview"),
                13.,
                INK,
            ))
        } else {
            switch
                .child(row_center(34., 0., 36., 32., tr("进程", "Tasks"), 13., INK))
                .child(
                    box_at(75., 6., 39., 20.)
                        .rounded(unit(7.))
                        .bg(rgb(HOVER))
                        .child(row_center(
                            0.,
                            0.,
                            39.,
                            20.,
                            self.tasks.rows.len().to_string(),
                            13.,
                            INK,
                        )),
                )
        };
        let subtitle = if self.dashboard_view == Dashboard::Sensors {
            tr("传感器", "Sensors")
        } else if self.stats.model.is_empty() {
            tr("系统监控", "System monitor")
        } else {
            &self.stats.model
        };
        let mut subtitle_width = 330.;
        if overview
            && d.updates.enabled()
            && let Some(tag) = d.updates.available()
        {
            subtitle_width = 178.;
            root = root.child(
                button(
                    350.,
                    11.,
                    144.,
                    format!("{} {tag}", tr("新版", "Update")),
                    true,
                )
                .on_mouse_down(MouseButton::Left, |_, _, _| send(OPEN_RELEASE)),
            );
        }
        let subtitle_text = |text: &str| {
            row_text(
                164.,
                10.,
                subtitle_width,
                32.,
                text,
                12.5,
                FAINT,
                false,
                false,
            )
        };
        #[cfg(all(windows, target_arch = "x86_64"))]
        let subtitle = match probe::status()
            .filter(|_| self.dashboard_view != Dashboard::Processes && !d.test)
        {
            Some(probe::Status::NeedsAuthorization) => button(
                164.,
                11.,
                178.,
                tr("硬件采集未授权 · 重新授权", "Sensor access · Retry"),
                true,
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, _, _, cx| {
                    probe::retry_authorization();
                    cx.notify();
                }),
            ),
            Some(probe::Status::Starting) => {
                subtitle_text(tr("正在启动硬件采集…", "Starting sensor access…"))
            }
            Some(probe::Status::Failed(message)) => subtitle_text(message),
            None => subtitle_text(subtitle),
        };
        #[cfg(not(all(windows, target_arch = "x86_64")))]
        let subtitle = subtitle_text(subtitle);
        root = root
            .child(bar(149., 18., 1., 16., GRID))
            .child(subtitle)
            .child(switch.on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, _| {
                    this.switch_dashboard(if this.dashboard_view == Dashboard::Overview {
                        Dashboard::Processes
                    } else {
                        Dashboard::Overview
                    });
                }),
            ))
            .child(
                key(764., 13., Icon::Settings, INK)
                    .on_mouse_down(MouseButton::Left, |_, _, _| send(21)),
            );
        let body = self.page_body();
        root.child(match self.dashboard_view {
            Dashboard::Processes => self.process_list(body, d, cx),
            Dashboard::Sensors => self.sensor_list(body, cx),
            Dashboard::Overview => self.overview(body, cx),
        })
    }
}
