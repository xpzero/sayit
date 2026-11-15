// 识别模块：trait 插座 + 分发（第 3 讲的落地）
pub mod fillers;
pub mod local;
pub mod openai_compatible;

use std::path::Path;
use tauri::AppHandle;

use crate::config::Config;

// 统一入口：看配置把活派给对应插头；口癖词清理在分发后统一过——本地/云端
// 两条路部吃同一套后处理，交付（注入/剪贴板/历史）拿到的都是干净版
pub fn transcribe(app: &AppHandle, cfg: &Config, wav: &Path) -> Result<String, String> {
    let raw = match cfg.stt.provider.as_str() {
        "openai_compatible" => openai_compatible::transcribe(cfg, wav),
        _ => local::transcribe(app, cfg, wav),
    }?;
    if !cfg.stt.clean_fillers {
        return Ok(raw);
    }
    // 生效词表：用户接管（Some）优先，null = 代码里的默认表（升级时默认表更新能到达
    // 未接管用户；接管后用户全权负责，想回默认点设置页「恢复默认」）
    let tokens: Vec<String> = cfg.stt.fillers.clone().unwrap_or_else(|| {
        fillers::DEFAULT_FILLERS.iter().map(|s| s.to_string()).collect()
    });
    let cleaned = fillers::clean_fillers(&raw, &tokens);
    if cleaned != raw {
        // [filler] 观测点：与 log show 交叉印证清理是否生效（清理量=删掉的字符数）
        println!(
            "[filler] 清理口癖：{} 字 → {} 字",
            raw.chars().count(),
            cleaned.chars().count()
        );
    }
    Ok(cleaned)
}
