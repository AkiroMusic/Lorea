//! Reusable right-click menus for list rows and other controls. The trigger
//! keeps its normal left-click behaviour; only the secondary mouse button
//! opens the menu, anchored to the control. Actions dismiss the menu after
//! running so a right-click never leaves a stale popup behind.
//! / 可复用的控件右键菜单：控件保留原有左键行为，仅次键打开并锚定到控件；
//! 动作执行后自动关闭，不留残留弹层。

use std::rc::Rc;

use gpui_kit::component::{ActiveTheme as _, StyledExt as _};
use gpui_kit::{
    AnyElement, ElementId, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};

type ContextAction = Rc<dyn Fn(&mut Window, &mut gpui_kit::App)>;

/// One row in a context menu. / 右键菜单中的一项。
pub struct ContextMenuItem {
    label: String,
    danger: bool,
    action: ContextAction,
}

impl ContextMenuItem {
    /// Creates a normal menu item. / 创建普通菜单项。
    pub fn new(
        label: impl Into<String>,
        action: impl Fn(&mut Window, &mut gpui_kit::App) + 'static,
    ) -> Self {
        Self {
            label: label.into(),
            danger: false,
            action: Rc::new(action),
        }
    }

    /// Marks a destructive action (red label). / 标记破坏性动作（红色文字）。
    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }
}

/// Wraps `trigger` so a right-click opens `items` next to it. The trigger is
/// laid out exactly as before; the popup is an overlay.
/// / 包装 `trigger`，右键时在其旁打开 `items`；触发器布局不变，弹层为覆盖层。
pub fn context_menu(
    id: impl Into<ElementId>,
    trigger: AnyElement,
    items: Vec<ContextMenuItem>,
) -> AnyElement {
    gpui_kit::base::Popover::new(id)
        .mouse_button(MouseButton::Right)
        .trigger_with(move |_, _, _| trigger)
        .content(move |_state, _window, cx| {
            let theme = cx.theme().clone();
            let popover = cx.entity();
            let mut menu = div()
                .v_flex()
                .min_w(px(168.))
                .p_1()
                .gap(px(1.))
                .rounded(px(6.))
                .border_1()
                .border_color(theme.border)
                .bg(theme.popover)
                .text_color(theme.popover_foreground)
                .text_size(px(12.));
            for (index, item) in items.into_iter().enumerate() {
                let popover = popover.clone();
                let action = item.action.clone();
                let label_color = if item.danger {
                    theme.danger
                } else {
                    theme.foreground
                };
                menu = menu.child(
                    div()
                        .id(format!("context-item-{index}"))
                        .w_full()
                        .px_2()
                        .py(px(5.))
                        .rounded(px(4.))
                        .cursor_pointer()
                        .text_color(label_color)
                        .hover(|style| style.bg(theme.list_hover))
                        .child(item.label)
                        .on_click(move |_, window, cx| {
                            action(window, cx);
                            popover.update(cx, |state, cx| {
                                state.dismiss(window, cx);
                            });
                        }),
                );
            }
            menu
        })
        .into_any_element()
}
