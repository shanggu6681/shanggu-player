//! 外部 AI 模块：一份放在 exe 之外的文本清单。
//!
//! 播放器只做三件事：读清单、显示成一个模块、在你点它的时候把当前视频交给
//! 清单里写的那个程序。真正的处理逻辑留在外部软件里 —— 对上就接，对不上就
//! 改清单，不用重新编译播放器。
//!
//! 清单位置：`%LOCALAPPDATA%\ShangguPlayer\ai\tools.txt`（首次启动自动生成
//! 示例）。改完在 AI 面板右上角点一下 ↻ 就会重新读。

use std::path::{Path, PathBuf};
use std::process::Command;

/// 一个外部模块：一个名字、一句说明、一个程序和一组参数。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AiTool {
    pub name: String,
    pub desc: String,
    pub exe: String,
    pub args: String,
}

/// Directory that holds the editable module list.
pub fn dir(data: &Path) -> PathBuf {
    data.join("ai")
}

/// The module list itself.
pub fn file(data: &Path) -> PathBuf {
    dir(data).join("tools.txt")
}

/// Reads the list, writing the sample one first if this is the first run.
pub fn load(data: &Path) -> Vec<AiTool> {
    let path = file(data);
    if !path.exists() {
        let _ = std::fs::create_dir_all(dir(data));
        let _ = std::fs::write(&path, SAMPLE);
        return parse(SAMPLE);
    }
    std::fs::read_to_string(&path).map(|t| parse(&t)).unwrap_or_default()
}

/// Re-reads without ever writing: a broken edit shows up as an empty list, not
/// as a silent overwrite of the user's file.
pub fn reload(data: &Path) -> Vec<AiTool> {
    std::fs::read_to_string(file(data)).map(|t| parse(&t)).unwrap_or_default()
}

/// Appends an outside module file to the list. Returns how many modules it held.
///
/// A plain text file is taken as module source and pasted in as written, comments
/// and all. Anything else that looks like a program becomes one module that
/// receives the open video: `exe` = the file, `args` = `{input}`.
pub fn import(data: &Path, src: &Path) -> Result<usize, String> {
    let text = std::fs::read_to_string(src).ok();
    let count = text.as_deref().map(|t| parse(t).len()).unwrap_or(0);
    let block = if count > 0 {
        text.unwrap_or_default().trim().to_owned()
    } else {
        let ext = src.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
        if !matches!(ext.as_str(), "exe" | "bat" | "cmd" | "ps1" | "py") {
            return Err("这个文件里没有模块定义（要以 [名字] 开头并写 exe = …）".to_owned());
        }
        let name = src.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "外部程序".to_owned());
        let path = src.to_string_lossy();
        format!("[{name}]\ndesc = 导入的外部程序，处理当前视频\nexe = \"{path}\"\nargs = \"{{input}}\"")
    };
    let path = file(data);
    let _ = std::fs::create_dir_all(dir(data));
    let mut body = std::fs::read_to_string(&path).unwrap_or_default();
    if body.is_empty() {
        body = SAMPLE.to_owned();
    }
    if !body.ends_with('\n') {
        body.push('\n');
    }
    body.push('\n');
    body.push_str(&block);
    body.push('\n');
    std::fs::write(&path, body).map_err(|e| format!("写不进清单：{e}"))?;
    Ok(count.max(1))
}

/// Drops the section called `name` from the list. Comments above it stay.
pub fn remove(data: &Path, name: &str) -> Result<(), String> {
    let path = file(data);
    let text = std::fs::read_to_string(&path).map_err(|e| format!("读不到清单：{e}"))?;
    let mut out: Vec<String> = Vec::new();
    let mut skipping = false;
    for raw in text.lines() {
        let line = raw.trim();
        if let Some(rest) = line.strip_prefix('[').and_then(|r| r.strip_suffix(']')) {
            skipping = rest.trim() == name;
            if skipping {
                // Drop the blank separator that introduced the section too.
                while out.last().is_some_and(|l| l.trim().is_empty()) {
                    out.pop();
                }
                continue;
            }
        }
        if !skipping {
            out.push(raw.to_owned());
        }
    }
    let mut body = out.join("\n");
    if !body.ends_with('\n') {
        body.push('\n');
    }
    std::fs::write(&path, body).map_err(|e| format!("写不进清单：{e}"))?;
    Ok(())
}

/// Drops a module that used to ship as a sample and no longer does.
///
/// Matched by its exact old name, so a module the user wrote themselves with a
/// similar name is left alone.
pub fn retire_old_samples(data: &Path) {
    const GONE: [&str; 1] = ["douyin-mcp-server 处理"];
    let path = file(data);
    if !path.exists() {
        return;
    }
    for name in GONE {
        let _ = remove(data, name);
    }
}

fn parse(text: &str) -> Vec<AiTool> {
    let mut out: Vec<AiTool> = Vec::new();
    let mut cur: Option<AiTool> = None;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(rest) = line.strip_prefix('[').and_then(|r| r.strip_suffix(']')) {
            if let Some(t) = cur.take() {
                out.push(t);
            }
            cur = Some(AiTool { name: rest.trim().to_owned(), ..AiTool::default() });
            continue;
        }
        let Some((key, value)) = line.split_once('=') else { continue };
        let Some(tool) = cur.as_mut() else { continue };
        let raw = value.trim();
        // A value wrapped as a whole in quotes loses them; quotes inside the
        // value are part of the command line and stay.
        let value = if raw.len() >= 2 && raw.starts_with('"') && raw.ends_with('"') {
            raw[1..raw.len() - 1].to_owned()
        } else {
            raw.to_owned()
        };
        match key.trim().to_ascii_lowercase().as_str() {
            "exe" | "程序" => tool.exe = value,
            "args" | "参数" => tool.args = value,
            "desc" | "说明" => tool.desc = value,
            _ => {}
        }
    }
    if let Some(t) = cur {
        out.push(t);
    }
    // 没有 exe 的条目不显示：它只会点出一句「找不到程序」。
    out.retain(|t| !t.name.is_empty() && !t.exe.is_empty());
    out
}

/// Runs one module against `input`.
///
/// Placeholders, all filled from the file being played:
/// `{input}` 完整路径，`{dir}` 所在文件夹，`{stem}` 不带扩展名的文件名，
/// `{ext}` 扩展名，`{outdir}` 同 `{dir}`（写输出时用）。
pub fn run(tool: &AiTool, input: &Path) -> Result<(), String> {
    if tool.exe.trim().is_empty() {
        return Err("这个模块还没填 exe".to_owned());
    }
    if !input.exists() {
        return Err("还没有打开视频".to_owned());
    }
    let exe = expand(&tool.exe, input);
    let exe_path = Path::new(&exe);
    if !exe_path.exists() {
        return Err(format!("找不到程序：{exe}"));
    }
    let work = input.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."));
    let mut cmd = Command::new(exe_path);
    cmd.args(split_args(&expand(&tool.args, input))).current_dir(&work);
    // 命令行工具不该在屏幕上闪一个黑框；需要界面的程序自己会开窗口。
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.spawn().map(|_| ()).map_err(|e| format!("启动失败：{e}"))
}

fn expand(text: &str, input: &Path) -> String {
    let dir = input.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    let stem = input.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = input.extension().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    text.replace("{input}", &input.to_string_lossy())
        .replace("{dir}", &dir)
        .replace("{outdir}", &dir)
        .replace("{stem}", &stem)
        .replace("{ext}", &ext)
}

/// Splits a command line on whitespace, keeping "quoted runs" together.
fn split_args(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    for ch in text.chars() {
        match ch {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// The sample list written on first run. Deliberately real: the first module
/// works out of the box with ffmpeg, the second is the user's own tool waiting
/// for its exe path.
const SAMPLE: &str = r#"# 上古播放器 · AI 模块清单
#
# 这个文件在 exe 外面，随时可改。改完回到播放器的 AI 面板，点右上角 ↻ 重新读取。
# 也可以点 ↻ 左边的 + 直接导入一份写好的模块文件。
#
# 每个模块以 [名字] 开头，下面写三行：
#   exe  = 要运行的程序（.exe / .bat / .cmd 都行，路径带空格要加引号）
#   args = 传给它的参数，可以用这些占位符：
#          {input} 完整路径  {dir} 所在文件夹  {stem} 文件名（无扩展名）
#          {ext} 扩展名      {outdir} 输出文件夹（同 {dir}）
#   desc = 在面板里显示的一句说明
#
# 点模块时播放器会先停掉播放（释放文件），再把参数交给外部程序。
# 在面板里右键某个模块可以直接删掉它。

[音频视频分离]
desc = 用 ffmpeg 把当前视频的音轨原样抽出来，存到视频同目录
exe = C:\ffmpeg\bin\ffmpeg.exe
args = -y -i "{input}" -vn -acodec copy "{outdir}\{stem}.m4a"
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_sections_and_skips_junk() {
        let text = "# c\n[一]\nexe = a.exe\nargs = -x \"{input}\"\ndesc = 说明\n\n[二]\nexe = b.exe\n[空]\ndesc = 没 exe\n";
        let tools = parse(text);
        assert_eq!(tools.len(), 2);
        assert_eq!(tools[0].name, "一");
        assert_eq!(tools[0].args, "-x \"{input}\"");
        assert_eq!(tools[1].exe, "b.exe");
    }

    #[test]
    fn imports_and_removes_a_section() {
        let tmp = std::env::temp_dir().join(format!("gu-ai-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(tmp.join("ai")).unwrap();
        let src = tmp.join("mod.txt");
        std::fs::write(&src, "[导入的]\ndesc = 说明\nexe = tool.exe\nargs = {input}\n").unwrap();
        assert_eq!(import(&tmp, &src).unwrap(), 1);
        // First run writes the sample list, then the import lands below it.
        let tools = reload(&tmp);
        assert_eq!(tools.len(), 2);
        assert_eq!(tools[1].name, "导入的");
        remove(&tmp, "导入的").unwrap();
        let tools = reload(&tmp);
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].name, "音频视频分离");
        // A bare program becomes one module that receives the video.
        let exe = tmp.join("工具.exe");
        std::fs::write(&exe, b"MZ").unwrap();
        assert_eq!(import(&tmp, &exe).unwrap(), 1);
        let tools = reload(&tmp);
        assert_eq!(tools.len(), 2);
        assert_eq!(tools[1].args, "{input}");
        assert_eq!(tools[1].name, "工具");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn expands_placeholders() {
        let p = Path::new("D:/片/演示 01.mp4");
        let s = expand("{dir}|{stem}|{ext}|{outdir}", p);
        assert_eq!(s, "D:/片|演示 01|mp4|D:/片");
    }

    #[test]
    fn splits_quoted_arguments() {
        assert_eq!(split_args("-i \"a b.mp4\" -vn"), vec!["-i", "a b.mp4", "-vn"]);
        assert_eq!(split_args("").len(), 0);
    }
}
