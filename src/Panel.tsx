// 悬浮面板 · 宣纸文人风
// 状态迁移一律过 panelState.ts 的 nextState（纯函数，断言在 panelState.test.ts）。
//
// 全程固定内容（用户拍板，抖动问题的终局方案）：听写期（唤醒/录音/识别）DOM 结构
// 完全固定——声纹条与状态灯同屏共存，相位变化只是属性级差异（声纹 canvas 内部起伏、
// 状态灯颜色/文字），没有任何结构切换。窗口几何固定（520×170），无任何盒级动画。
// 结果态是整个周期唯一一次内容替换（终端态，自动收起）。历史教训见 AGENTS.md。
import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { badgeKeyOf, injectedOk, lampOf, nextState, type PanelState } from "./panelState";

const BARS = 30;

export default function Panel() {
  const [state, setState] = useState<PanelState>({ kind: "idle" });
  // 复制按钮反馈态（2026-11-12）：idle=可点 / busy=写入中（禁用防连点）/ copied=已复制 ✓。
  // 纯按钮级 UI 态，不过 panelState（面板状态机只管相位，反馈是动作结果）
  const [copyUi, setCopyUi] = useState<"idle" | "busy" | "copied">("idle");
  // 当前相位镜像：复制回调是异步的，回来时面板可能已翻篇（如已开新一轮听写）——
  // 翻篇后反馈/收板一律不做（守卫与 waveActiveRef 同款形状）
  const kindRef = useRef(state.kind);
  kindRef.current = state.kind;
  const hideTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const autoHide = useRef(5); // 面板自动收起秒数（启动时从配置读）
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const ampRef = useRef(0); // Rust 每 50ms 推来的 RMS，动画只读它

  useEffect(() => {
    invoke<{ panel: { autoHideSeconds: number } }>("get_config").then((c) => {
      autoHide.current = c.panel.autoHideSeconds;
    });

    const unsubs: Promise<UnlistenFn>[] = [
      listen<{ active: boolean; opening?: boolean }>("recording", (e) => {
        if (e.payload.active) {
          if (hideTimer.current) clearTimeout(hideTimer.current); // 新录音取消自动收起
          ampRef.current = 0;
        }
        setState((prev) =>
          nextState(prev, {
            type: "recording",
            active: e.payload.active,
            opening: e.payload.opening,
          }),
        );
      }),
      listen<{ stage: string; note?: string }>("phase", (e) => {
        setState((prev) =>
          nextState(prev, {
            type: "phase",
            stage: e.payload.stage,
            note: e.payload.note,
          }),
        );
      }),
      listen<{
        text?: string;
        error?: string;
        injected?: boolean;
        reason?: string | null;
      }>("result", (e) => {
        const ev = {
          type: "result",
          text: e.payload.text,
          error: e.payload.error,
          injected: e.payload.injected,
          reason: e.payload.reason,
        } as const;
        setCopyUi("idle"); // 新结果事件即新一轮：复制按钮反馈态复位（防上一轮"已复制"冻结到下一轮）
        setState((prev) => nextState(prev, ev));
        // 注入成功：文字已落进用户光标处，面板即刻收起（判据与 nextState 共用一处）
        if (injectedOk(ev)) {
          invoke("hide_panel").catch(() => {});
          return;
        }
        // 失败/未注入：结果胶囊停 autoHide 秒。先清旧定时器——连发 result（如无模型
        // 冷启动不走 recording 事件）时，残留的旧 timer 会提前收起新结果
        if (hideTimer.current) clearTimeout(hideTimer.current);
        hideTimer.current = setTimeout(() => {
          invoke("hide_panel").catch(() => {});
          // 窗口隐藏后把面板状态复位到 idle：下次 show 的首帧不会闪上一轮结果
          // （SHOW_PENDING 已删，无人复位的话旧结果冻结在隐藏的 webview 里——三轮 D4）
          setState((prev) => nextState(prev, { type: "recording", active: false }));
        }, autoHide.current * 1000);
      }),
      listen<{ rms: number }>("level", (e) => {
        ampRef.current = e.payload.rms;
      }),
    ];
    return () => unsubs.forEach((u) => u.then((f) => f()));
  }, []);

  const waveActive = state.kind === "recording";
  // 听写期固定布局的相位视图（纯函数映射，断言在 panelState.test.ts）：
  // DOM 结构全程不变，只有属性级变化——声纹起伏在 canvas 内部，状态灯换颜色/文字
  const lamp = lampOf(state.kind);
  const live = lamp.live;

  // 声纹状态提升到 ref：听写三相（唤醒/录音/识别）共用一份条形/AGC 峰值——
  // effect 只以 live 为依赖，不因 waveActive 翻转重跑（重跑会重置条形，停止录音瞬间
  // 一帧瞬跳到底，三轮审查 D3）。跨周期（live 变 false）才清场，下一轮全新相位
  const barsRef = useRef<{ cur: number; ph: number; sp: number }[] | null>(null);
  const peakRef = useRef(0.01); // AGC 滚动峰值：麦克风电平差 50 倍，固定放大系数治不了
  const waveActiveRef = useRef(waveActive);
  waveActiveRef.current = waveActive;

  // 声纹动画：canvas 在整个听写期常驻（live 才渲染），唤醒/识别阶段目标音量为 0——
  // 条形经 dt*14 平滑落回底线（停止说话/停止录音都是落下，不是结构切换）
  useEffect(() => {
    if (!live) {
      barsRef.current = null;
      peakRef.current = 0.01;
      return;
    }
    const cv = canvasRef.current;
    const ctx = cv?.getContext("2d");
    if (!cv || !ctx) return;

    if (!barsRef.current) {
      barsRef.current = Array.from({ length: BARS }, () => ({
        cur: 0.04,
        ph: Math.random() * Math.PI * 2,
        sp: 1.6 + Math.random() * 2.2,
      }));
    }
    const bars = barsRef.current;
    const clamp01 = (v: number) => Math.max(0, Math.min(1, v));
    let raf = 0;
    let t = 0;
    let last = performance.now();
    // 点火冲量（waveActive false→true 瞬间的 400ms 增益加成）
    let igniteAt = 0;
    let wasActive = false;

    const tick = (now: number) => {
      const dt = Math.min(0.06, (now - last) / 1000);
      last = now;
      t += dt;
      const W = cv.width;
      const H = cv.height;
      ctx.clearRect(0, 0, W, H);

      const isRec = waveActiveRef.current;
      if (isRec && !wasActive) igniteAt = now;
      wasActive = isRec;

      // 点火增益：400ms 内从 ~2 衰减到 1（条形从底部弹射过冲）
      let boost = 1;
      if (isRec && igniteAt > 0) {
        const e = now - igniteAt;
        if (e < 400) boost = 1 + 1.0 * Math.exp(-3.5 * (e / 400)) * Math.cos((e / 400) * Math.PI * 2.5);
      }

      // AGC
      peakRef.current = Math.max(peakRef.current * 0.995, ampRef.current, 0.005);
      // 非录音相位（唤醒/识别）目标音量为 0：声纹平滑落底，视觉语义 = 没在收声
      const amp = isRec ? clamp01((ampRef.current / peakRef.current) * 0.85) : 0;
      const gap = 4;
      const bw = 7; // 2x 画布：屏上 3.5px 条宽
      const total = BARS * bw + (BARS - 1) * gap;
      const x0 = (W - total) / 2;
      const mid = H / 2;
      for (let k = 0; k < BARS; k++) {
        const b = bars[k];
        const env = 0.45 + 0.55 * Math.sin((Math.PI * (k + 0.5)) / BARS); // 中间高两侧低
        const wig = 0.5 + 0.5 * Math.sin(t * b.sp + b.ph);
        const target = clamp01(amp * boost * (0.25 + 0.75 * env * (0.45 + 0.55 * wig)));
        b.cur += (target - b.cur) * Math.min(1, dt * 14); // 平滑起落
        const h = Math.max(2.4, b.cur * H * 0.86);
        const x = x0 + k * (bw + gap);
        ctx.globalAlpha = 0.55 + 0.4 * b.cur;
        ctx.fillStyle = "#c6462f";
        ctx.beginPath();
        if (ctx.roundRect) ctx.roundRect(x, mid - h / 2, bw, h, bw / 2);
        else ctx.rect(x, mid - h / 2, bw, h);
        ctx.fill();
      }
      ctx.globalAlpha = 1;
      raf = requestAnimationFrame(tick);
    };
    raf = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(raf);
  }, [live]);

  // 结果徽标键（纯函数，断言在 panelState.test.ts）：后端 reason → 徽标分支单一事实源
  const badge = state.kind === "result" && !state.error ? badgeKeyOf(state) : null;

  // 立即收板（2026-11-11 用户拍板；2026-11-12 修订：「复制」不再即点即收——等真实写入
  // 完成亮「已复制 ✓」停 300ms 再收）。「去开启」等动作按钮、点到空白处仍即刻消失，
  // 不等 5s 自动收起。与 autoHide 定时器同款收尾（藏窗 + 状态复位，下次 show 首帧干净）
  const dismissPanel = () => {
    if (hideTimer.current) clearTimeout(hideTimer.current);
    invoke("hide_panel").catch(() => {});
    setState((prev) => nextState(prev, { type: "recording", active: false }));
  };

  // 内容区：听写期 = 固定布局（声纹 + 状态灯同屏共存）；结果态是唯一一次内容替换
  // 暖机态（非录音中）：声纹条几乎不可见——"看到暗的=还不能说话"是强视觉信号
  const content = live ? (
    <div className="live-row">
      <canvas ref={canvasRef} className="wave" width={352} height={88} aria-label="录音声纹" />
      <span className={`live-icon ${lamp.dot}`} aria-label={lamp.label}>
        <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
          <rect x="9" y="2" width="6" height="12" rx="3" />
          <path d="M5 10v1a7 7 0 0 0 14 0v-1" />
          <path d="M12 18v4" />
        </svg>
      </span>
      <span className="live-label">{lamp.label}</span>
    </div>
  ) : state.kind === "result" ? (
      state.error ? (
        <>
          <div className="pill-error">{state.error}</div>
          {state.reason === "no_model" && (
            <button
              className="pill-btn"
              onClick={() => {
                invoke("open_settings", { tab: "model" }).catch(() => {});
                dismissPanel();
              }}
            >
              去模型库下载 →
            </button>
          )}
          {(state.reason === "silent_mic" || state.reason === "mic_denied") && (
            <button
              className="pill-btn"
              onClick={() => {
                invoke("open_mic_settings").catch(() => {});
                dismissPanel();
              }}
            >
              去系统设置检查麦克风 →
            </button>
          )}
          {state.reason === "copy_fail" && (
            <>
              {/* 复制失败（2026-11-12 用户拍板）：不主动收板，指路历史页——文字已在那里 */}
              <div className="pill-hint">这段话已保存在 设置 → 历史，可去那里复制</div>
              <button
                className="pill-btn"
                onClick={() => {
                  invoke("open_settings", { tab: "history" }).catch(() => {});
                  dismissPanel();
                }}
              >
                去历史复制 →
              </button>
            </>
          )}
          {state.reason === "accessibility" && (
            <button
              className="pill-btn"
              onClick={() => {
                invoke("open_accessibility_settings").catch(() => {});
                dismissPanel();
              }}
            >
              去开启辅助功能 →
            </button>
          )}
        </>
      ) : (
        <>
          <div className="pill-result-text">{state.text}</div>
          <div className="result-actions">
            {badge === "injected" && <span className="injected-badge">✓ 已插入</span>}
            {badge === "accessibility" && (
              <button
                className="pill-btn warn"
                onClick={() => {
                  invoke("open_accessibility_settings").catch(() => {});
                  dismissPanel();
                }}
              >
                未插入 · 去开辅助功能权限
              </button>
            )}
            {badge === "no_input_focus" && (
              <span
                className="injected-badge miss"
                title="当前没有可输入的地方（比如点了桌面或文件）。点「复制」，再到想输入的位置粘贴。这段话也保存在 设置 → 历史。"
              >
                这里打不了字 · 复制后去粘贴
              </span>
            )}
            {badge === "unsure_focus" && (
              <span
                className="injected-badge miss"
                title="没能确认光标在哪。点「复制」，再到想输入的位置粘贴更稳妥。这段话也保存在 设置 → 历史。"
              >
                没找到输入位置 · 复制后去粘贴
              </span>
            )}
            {badge === "miss" && (
              <span
                className="injected-badge miss"
                title="自动插入没有成功。点「复制」，再到想输入的位置粘贴。这段话也保存在 设置 → 历史。"
              >
                没插进去 · 复制后去粘贴
              </span>
            )}
            <button
              className="pill-btn"
              disabled={copyUi !== "idle"}
              onClick={() => {
                // 复制反馈契约（2026-11-12）：等真实写入完成（copy_text 返回）才亮
                // 「已复制 ✓」，停 300ms 收板；失败不收板（后端 copy_fail 事件重绘
                // 错误视图 + 去历史复制指路）。旧契约"收板与复制并行"（面板绝不等
                // 剪贴板）就此作废——慢写场景面板多停片刻是诚实的干活态
                if (copyUi !== "idle") return;
                if (hideTimer.current) clearTimeout(hideTimer.current); // 收板时机自己接管，防 5s 定时器打断反馈
                setCopyUi("busy");
                invoke("copy_text", { text: state.text ?? "" })
                  .then(() => {
                    if (kindRef.current !== "result") return; // 反馈期面板已翻篇，静默
                    setCopyUi("copied");
                    setTimeout(() => {
                      if (kindRef.current === "result") dismissPanel();
                    }, 300);
                  })
                  .catch(() => {
                    // 失败不收板：后端 copy_text 已 emit copy_fail 结果事件（错误视图接管）
                  });
              }}
            >
              {copyUi === "copied" ? "已复制 ✓" : "复制"}
            </button>
          </div>
        </>
      )
    ) : null;

  return (
    <div
      className="panel-root"
      onClick={(e) => {
        // 点空白即收（仅结果态）：胶囊内点击不触发（target 不是根），听写中不收（工作 UI）。
        // 面板**外**的点击由后端 tap 的鼠标分支收（try_click_outside_hide），两端合壁
        if (state.kind === "result" && e.target === e.currentTarget) dismissPanel();
      }}
    >
      {/* idle（窗口已隐藏/将隐藏）不渲染胶囊；听写周期内 .pill 恒定不重挂 */}
      {state.kind !== "idle" && <div className="pill">{content}</div>}
    </div>
  );
}
