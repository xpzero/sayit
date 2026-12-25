// Fn 手势状态机：Fn 被设为快捷键时的"抬起裁决"（2026-11-30 契约）。
//
// 契约：Fn 单独按下再松开 = 一次触发；按住期间夹了任何键
// （主键 keyDown / 其他修饰键 flagsChanged / 按下瞬间已有修饰符按着）
// = 手势污染，静默放弃、不吞任何键——Fn+F1 调亮度这类系统组合不再误触听写。
// 代价：触发（面板出现）从按下瞬间挪到松开瞬间，约晚一个按键时长（50–150ms）。
//
// 与 macOS 系统对 Fn 单按（听写/表情选择）同款做法：只有松开时才能知道
// 整个按住窗口有没有夹键。快捷键录入路径（capturing）本就是抬起判定，
// 语义因此对齐。
//
// 状态推进走原子量（tap 回调禁锁：等锁 >1s 系统禁 tap）。
// 裁决逻辑是纯函数，断言见 tests。
use std::sync::atomic::{AtomicBool, Ordering};

// CGEvent 修饰符位（与 tap.rs 同一来源：CGEventFlags）
const MOD_SHIFT: u64 = 1 << 17;
const MOD_CTRL: u64 = 1 << 18;
const MOD_OPTION: u64 = 1 << 19;
const MOD_COMMAND: u64 = 1 << 20;
const MOD_ALL: u64 = MOD_SHIFT | MOD_CTRL | MOD_OPTION | MOD_COMMAND;
const FN_FLAG: u64 = 1 << 23;

pub const K_FN: i64 = 63; // flagsChanged 事件里 Fn 自带的键码

// Fn 当前按住（手势窗口开着）。窗口丢了抬起事件（tap 重建期）也无害：
// 下一个 Fn 按下会重置全部状态，自愈
static FN_HELD: AtomicBool = AtomicBool::new(false);
// 手势窗口内夹过键（主键/修饰键/出生污染）。Fn 按下时清零、抬起时消费
static MAIN_SEEN: AtomicBool = AtomicBool::new(false);

/// flagsChanged 事件推进手势状态机的裁决结果（副作用由调用方编排）
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// 与 Fn 手势无关的修饰键变化（窗口内会顺手污染，见 on_flags_changed）
    OtherModifier,
    /// Fn 按下，手势窗口开启（裁决在将来）
    Press,
    /// Fn 抬起且手势干净：捕获态录入 Fn 令牌 / 触发态 dispatch，由调用方决定
    CleanRelease,
    /// Fn 抬起但手势被污染：静默放弃、不吞任何键
    PollutedRelease,
}

/// 处理一条 flagsChanged。窗口外的修饰键事件污染无副作用——
/// MAIN_SEEN 只在 Fn 抬起时消费，且 Fn 按下时总先清零
pub fn on_flags_changed(keycode: i64, flags: u64) -> Outcome {
    if keycode != K_FN {
        if FN_HELD.load(Ordering::Relaxed) {
            MAIN_SEEN.store(true, Ordering::Relaxed);
        }
        return Outcome::OtherModifier;
    }

    if flags & FN_FLAG != 0 {
        // 按下：开窗口、清零，出生污染（先按住 Shift 再按 Fn）即刻标记
        FN_HELD.store(true, Ordering::Relaxed);
        MAIN_SEEN.store(press_polluted(flags), Ordering::Relaxed);
        return Outcome::Press;
    }

    // 抬起：关窗口、裁决
    FN_HELD.store(false, Ordering::Relaxed);
    if release_clean(flags, MAIN_SEEN.load(Ordering::Relaxed)) {
        Outcome::CleanRelease
    } else {
        Outcome::PollutedRelease
    }
}

/// keyDown 侧的污染标记：捕获期（防误录裸 Fn）或 Fn 手势窗口内的任何按键
/// （含注册组合键——Fn+⌥Space 时 ⌥Space 照常按自己的语义触发吞键，两套判定互不干扰）
pub fn mark_main_seen() {
    MAIN_SEEN.store(true, Ordering::Relaxed);
}

/// Fn 当前是否按住（手势窗口开着）——keyDown 侧判定要不要污染标记用
pub fn fn_held() -> bool {
    FN_HELD.load(Ordering::Relaxed)
}

/// Fn 按下瞬间的出生污染判定（纯函数，断言见 tests）
fn press_polluted(flags: u64) -> bool {
    flags & MOD_ALL != 0
}

/// Fn 抬起瞬间的手势裁决（纯函数，断言见 tests）
fn release_clean(flags: u64, main_seen: bool) -> bool {
    flags & MOD_ALL == 0 && !main_seen
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fn手势_单按干净() {
        // 干净手势：按下无修饰符、窗口无夹键、抬起无残留 → 触发
        assert!(release_clean(0, false));
        assert!(release_clean(FN_FLAG, false), "只有 Fn 位不算修饰符");
    }

    #[test]
    fn fn手势_窗口内夹主键则放弃() {
        assert!(!release_clean(0, true), "夹过主键 → 放弃");
        assert!(!release_clean(FN_FLAG, true));
    }

    #[test]
    fn fn手势_抬起时修饰符残留则放弃() {
        // Fn+Shift 只松 Fn：抬起事件 flags 里 Shift 还在 → 放弃
        assert!(!release_clean(FN_FLAG | MOD_SHIFT, false));
        assert!(!release_clean(MOD_OPTION, false));
        // 夹键 + 残留叠加 → 放弃
        assert!(!release_clean(MOD_COMMAND, true));
    }

    #[test]
    fn fn手势_出生污染_按下时已有修饰符() {
        // 干净按下：无修饰符（FN_FLAG 位不算）
        assert!(!press_polluted(0));
        assert!(!press_polluted(FN_FLAG));
        // 先按住 Shift 再按 Fn：按下事件 flags 已带修饰符 → 出生即污染
        assert!(press_polluted(FN_FLAG | MOD_SHIFT));
        assert!(press_polluted(MOD_OPTION));
        assert!(press_polluted(MOD_ALL));
    }
}
