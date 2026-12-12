//! Unified motion tokens (plan §3.1/§3.2 polish): one duration, one bezier
//! easing, and shared fade/rise entrances so every transition reads the same.
//! All animations are one-shot entrance effects with stable element ids (they
//! never restart on keystrokes), and GPUI automatically renders the final
//! state when the system requests reduced motion.
//!
//! / 统一动效 token（§3.1/§3.2 打磨）：统一时长、统一贝塞尔缓动，以及共享的
//! 淡入/上浮入口，保证全部过渡观感一致。均为一次性入场动效，元素 ID 稳定
//! （不会因输入重绘重播）；系统开启"减少动态效果"时由 GPUI 自动呈现终态。

use std::time::Duration;

use gpui_kit::{Animation, AnimationExt as _, AnyElement, IntoElement, SharedString, Styled, px};

/// The single entrance duration every transition shares.
/// / 所有过渡共用的统一入场时长。
pub const MOTION_DURATION: Duration = Duration::from_millis(180);

/// The unified decelerate bezier, cubic-bezier(0.2, 0, 0, 1): fast start,
/// gentle settle — reads calm for entrances across the app.
/// / 统一的减速贝塞尔 cubic-bezier(0.2, 0, 0, 1)：起步快、收尾缓，入场观感沉稳。
pub fn emphasized(delta: f32) -> f32 {
    cubic_bezier(0.2, 0.0, 0.0, 1.0, delta)
}

/// Solves the y value of a cubic bezier at `x` (control-point x values must
/// stay in 0..=1 so x(t) is monotonic). Bisection is plenty precise for
/// motion and cannot fail.
/// / 求三次贝塞尔在 x 处的 y 值（控制点 x 须在 0..=1 内保证 x(t) 单调）。
/// 二分法精度对动效绰绰有余且不会失手。
fn cubic_bezier(x1: f32, y1: f32, x2: f32, y2: f32, x: f32) -> f32 {
    fn sample(t: f32, a1: f32, a2: f32) -> f32 {
        // (1-t)^3*0 + 3t(1-t)^2*a1 + 3t^2(1-t)*a2 + t^3*1
        let one_minus = 1.0 - t;
        3.0 * t * one_minus * one_minus * a1 + 3.0 * t * t * one_minus * a2 + t * t * t
    }
    let x = x.clamp(0.0, 1.0);
    let mut low = 0.0_f32;
    let mut high = 1.0_f32;
    let mut t = x;
    for _ in 0..12 {
        let current = sample(t, x1, x2);
        if (current - x).abs() < 1.0e-5 {
            break;
        }
        if current < x {
            low = t;
        } else {
            high = t;
        }
        t = (low + high) / 2.0;
    }
    sample(t, y1, y2)
}

/// The shared entrance animation: one duration, one easing.
/// / 共享的入场动画：统一时长、统一缓动。
pub fn motion() -> Animation {
    Animation::new(MOTION_DURATION).with_easing(emphasized)
}

/// Fade-in entrance (opacity 0 → 1). Works on any styleable element (Div
/// chains), which is every call site in this app.
/// / 淡入入场（透明度 0 → 1）。适用于所有可样式化元素（Div 链），即本项目
/// 全部调用点。
pub fn fade_in<E: IntoElement + Styled + 'static>(
    id: impl Into<SharedString>,
    el: E,
) -> AnyElement {
    el.with_animation(id.into(), motion(), |el, delta| el.opacity(delta))
        .into_any_element()
}

/// Rise-in entrance (fade plus a 6 dp upward settle).
/// / 上浮入场（淡入叠加 6dp 的下落归位）。
pub fn rise_in<E: IntoElement + Styled + 'static>(
    id: impl Into<SharedString>,
    el: E,
) -> AnyElement {
    el.with_animation(id.into(), motion(), |el, delta| {
        el.opacity(delta).top(px((1.0 - delta) * 6.0))
    })
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{MOTION_DURATION, cubic_bezier, emphasized};

    #[test]
    fn bezier_hits_known_endpoints_and_midpoint() {
        // Identity curve (controls on the diagonal) stays on the diagonal.
        // / 控制点在对角线上的恒等曲线仍在对角线上。
        assert!((cubic_bezier(0.0, 0.0, 1.0, 1.0, 0.25) - 0.25).abs() < 1.0e-4);
        assert!((cubic_bezier(0.0, 0.0, 1.0, 1.0, 0.75) - 0.75).abs() < 1.0e-4);
        // Symmetric control points keep the midpoint symmetric.
        // / 对称控制点的中点保持对称。
        assert!((cubic_bezier(0.2, 0.0, 0.8, 1.0, 0.5) - 0.5).abs() < 1.0e-4);
        // The emphasized curve decelerates: past the first quarter it has
        // already covered most of the distance.
        // / 减速曲线：四分之一时间已走过大半距离。
        assert!(
            emphasized(0.25) > 0.55,
            "emphasized(0.25) = {}",
            emphasized(0.25)
        );
        assert!((emphasized(1.0) - 1.0).abs() < 1.0e-5);
        assert_eq!(emphasized(0.0), 0.0);
        // Out-of-range inputs clamp instead of panicking.
        // / 越界输入 clamp 而非 panic。
        assert_eq!(emphasized(-0.5), 0.0);
    }

    #[test]
    fn duration_is_the_shared_token() {
        assert_eq!(MOTION_DURATION.as_millis(), 180);
    }
}
