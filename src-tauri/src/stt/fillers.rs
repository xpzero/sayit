// 口癖词清理（2026-11-12 用户拍板）：识别结果的纯文本后处理。
// 规则核心是"整段精确匹配才删"：按标点/空白把文本切段，段内容恰好是口癖词的
// 1–3 次重复（呃/呃呃/呃呃呃、那个/那个那个）才整段删除（连同尾部一个标点），
// 词语内部的字永不动——「好啊」「是啊」「那个东西」天然安全。
//
// 词表两层：
// - DEFAULT_FILLERS：默认表（纯声音填充音，无语义，删了零信息损失），锁死并带单测；
//   「额/恩」是 ASR 对“呃/嗯”之音的常见错字变体，「um/uh/…」覆盖说英文场景。
// - 用户接管表（设置 → 识别页「更新词表」，config.stt.fillers = Some 时生效）：
//     用户对全量清单自由增删——想删「呃」删「呃」，想加「那个」加「那个」（话语标记类
//     有真实语义，「那个」会删「那个，我们」、不动「那个东西」，用户自己权衡）。
// 全部被清空时回退原文（整段听写只有口癖时，交付原文比交付空串诚实）。

/// 默认口癖词表（小写；中文无大小写之分）——前端展示列表在 RecPane.tsx 同步了一份
pub const DEFAULT_FILLERS: &[&str] = &[
    "呃", "嗯", "啊", "哦", "噢", "诶", "欸", "额", "恩", "哎", "唉", "呣", "唔", "嗯哼",
    "um", "umm", "uh", "uhh", "er", "erm", "ah", "hmm", "hmmm", "mmm",
];

/// 段是否为某口癖词的 1–3 次重复（英文不区分大小写）
fn is_filler_segment(seg: &str, tokens: &[String]) -> bool {
    let lower = seg.to_lowercase();
    tokens.iter().any(|t| (1..=3).any(|n| lower == t.repeat(n)))
}

fn is_delim(c: char) -> bool {
    matches!(c, '，' | '。' | '！' | '？' | '；' | '、' | '：' | ',' | '.' | '!' | '?' | ';' | ' ')
        || c.is_whitespace()
}

enum Item {
    Seg(String),
    Delim(char),
}

/// 清理口癖词：text 原文，tokens 生效词表（默认表或用户接管表，内部会归一化）
pub fn clean_fillers(text: &str, tokens: &[String]) -> String {
    if tokens.is_empty() {
        return text.to_string(); // 空表：开关开着也不清理（用户明确接管为空）
    }
    // 归一化：trim、去空、统一小写、去重
    let mut toks: Vec<String> = Vec::new();
    for t in tokens {
        let t = t.trim().to_lowercase();
        if !t.is_empty() && !toks.contains(&t) {
            toks.push(t);
        }
    }
    if toks.is_empty() {
        return text.to_string();
    }

    // 切段：内容段与分隔符交替（连续分隔符各自成项）
    let mut items: Vec<Item> = Vec::new();
    let mut cur = String::new();
    for c in text.chars() {
        if is_delim(c) {
            if !cur.is_empty() {
                items.push(Item::Seg(std::mem::take(&mut cur)));
            }
            items.push(Item::Delim(c));
        } else {
            cur.push(c);
        }
    }
    if !cur.is_empty() {
        items.push(Item::Seg(cur));
    }

    // 标记删除：口癖段 + 紧随的一个分隔符；并记录删的是否在头/尾
    // （尾部口癖删掉后，它前面的标点会变成悬空逗号——“就这些，嗯。”→“就这些”）
    let mut drop = vec![false; items.len()];
    let mut removed = false;
    let mut dropped_at_start = false;
    let mut dropped_at_end = false;
    for i in 0..items.len() {
        if let Item::Seg(s) = &items[i] {
            if is_filler_segment(s, &toks) {
                drop[i] = true;
                if items.get(i + 1).is_some_and(|it| matches!(it, Item::Delim(_))) {
                    drop[i + 1] = true;
                }
                removed = true;
                let has_seg_before = items[..i].iter().any(|it| matches!(it, Item::Seg(_)));
                let has_seg_after = items[i + 1..].iter().any(|it| matches!(it, Item::Seg(_)));
                if !has_seg_before {
                    dropped_at_start = true;
                }
                if !has_seg_after {
                    dropped_at_end = true;
                }
            }
        }
    }
    if !removed {
        return text.to_string(); // 无命中：原文直返（连分配都省）
    }

    let mut out: String = items
        .iter()
        .zip(drop.iter())
        .filter(|(_, d)| !**d)
        .map(|(it, _)| match it {
            Item::Seg(s) => s.clone(),
            Item::Delim(c) => c.to_string(),
        })
        .collect();

    // 头/尾删空后修剪悬空标点（只在删过的情况下动，正常句末标点绝不误伤）
    if dropped_at_start {
        out = out.trim_start_matches(is_delim).to_string();
    }
    if dropped_at_end {
        out = out.trim_end_matches(is_delim).to_string();
    }

    // 全清成空 → 回退原文（整段只有口癖：交付原文比空串诚实）
    if out.trim().is_empty() {
        return text.to_string();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clean(text: &str) -> String {
        let toks: Vec<String> = DEFAULT_FILLERS.iter().map(|s| s.to_string()).collect();
        clean_fillers(text, &toks)
    }

    // ---------- 真实听写样本（history.json 实测形态） ----------
    #[test]
    fn 句首口癖() {
        assert_eq!(clean("呃，可以的。"), "可以的。");
        assert_eq!(clean("哦，我理解你说的那个细节。"), "我理解你说的那个细节。");
    }

    #[test]
    fn 句中口癖() {
        assert_eq!(clean("换一个，呃，用户层面"), "换一个，用户层面");
        assert_eq!(clean("也就是说，呃，全科、专科这两种就可以了"), "也就是说，全科、专科这两种就可以了");
        assert_eq!(clean("可以，呃，安装NPM包吗？"), "可以，安装NPM包吗？");
    }

    #[test]
    fn 句号后的口癖() {
        assert_eq!(clean("还有两个问题。嗯，一个是不用"), "还有两个问题。一个是不用");
    }

    // ---------- 叠字与英文 ----------
    #[test]
    fn 叠字口癖() {
        assert_eq!(clean("呃呃，好的"), "好的");
        assert_eq!(clean("嗯嗯嗯。开始吧"), "开始吧");
    }

    #[test]
    fn 英文口癖不区分大小写() {
        assert_eq!(clean("Um, let me uh think."), "let me think.");
        assert_eq!(clean("Hmm, OK"), "OK");
    }

    // ---------- 保护：正文绝不能被误伤 ----------
    #[test]
    fn 含语气字的词语不动() {
        let s = "好啊，是啊，哎呀，那个东西，嗯哼着歌";
        assert_eq!(clean(s), s);
    }

    #[test]
    fn 无口癖原文直返() {
        let s = "今天天气不错。我们去吃饭。";
        assert_eq!(clean(s), s);
        assert_eq!(clean(""), "");
    }

    // ---------- 头尾修剪与兜底 ----------
    #[test]
    fn 尾部口癖修剪悬空标点() {
        assert_eq!(clean("就这些，嗯。"), "就这些");
        assert_eq!(clean("就这样吧，啊"), "就这样吧");
    }

    #[test]
    fn 全口癖回退原文() {
        assert_eq!(clean("呃，嗯。"), "呃，嗯。");
        assert_eq!(clean("呃呃呃"), "呃呃呃");
    }

    // ---------- 用户接管词表（全量清单自由增删） ----------
    #[test]
    fn 自定义词_整段匹配() {
        // 加「那个」：删独立段，不动词语内部
        let toks: Vec<String> = ["那个"].iter().map(|s| s.to_string()).collect();
        assert_eq!(
            clean_fillers("那个，我们去那个地方", &toks),
            "我们去那个地方"
        );
        // 自定义词的 1–3 次重复（结巴形态）
        assert_eq!(clean_fillers("那个那个，行吧", &toks), "行吧");
    }

    #[test]
    fn 删掉默认词_该词原样保留() {
        // 用户从默认表里删了「呃」：呃不再被清理，其他照常
        let toks: Vec<String> = DEFAULT_FILLERS
            .iter()
            .filter(|w| **w != "呃")
            .map(|s| s.to_string())
            .collect();
        assert_eq!(clean_fillers("呃，好的，嗯，行", &toks), "呃，好的，行");
    }

    #[test]
    fn 空词表_不清理() {
        // 用户接管为空表：开关开着也不清理（诚实行为，设置页有提示）
        assert_eq!(clean_fillers("呃，好的", &[]), "呃，好的");
    }

    #[test]
    fn 词表归一化_空白大小写与重复() {
        let toks: Vec<String> = [" Like ", "", "like", "那个"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(clean_fillers("Like, 那个， ok", &toks), "ok");
    }

    #[test]
    fn 默认表() {
        // 锁死词表内容（增删默认词必须过这里——单测是默认表的守卫）
        assert!(DEFAULT_FILLERS.contains(&"呃"));
        assert!(DEFAULT_FILLERS.contains(&"嗯"));
        assert!(DEFAULT_FILLERS.contains(&"啊"));
        assert!(DEFAULT_FILLERS.contains(&"哦"));
        assert!(DEFAULT_FILLERS.contains(&"额"));
        assert!(DEFAULT_FILLERS.contains(&"恩"));
        assert!(DEFAULT_FILLERS.contains(&"um"));
        assert!(DEFAULT_FILLERS.contains(&"uh"));
    }
}
