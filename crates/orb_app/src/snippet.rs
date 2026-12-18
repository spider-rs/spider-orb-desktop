//! The open session as code for the public `spider-browser` SDK.
//!
//! A snippet is built from the session's options and its address, and from nothing
//! else. The API key is never an input here, so it cannot end up in one: every
//! snippet reads the key from the `SPIDER_API_KEY` environment variable.

use orb_core::{Browser, Captcha, SessionOptions};

/// The address a snippet loads when the session has none yet.
const EXAMPLE: &str = "https://example.com";

// The Rust snippet is written and tested, and the window does not offer it yet:
// `SpiderBrowser::init` in spider-browser 0.4.0 waits for an answer before anything
// reads the socket, so the snippet would time out. Add it to `SHOWN` when the crate
// is fixed.
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    TypeScript,
    Python,
    Rust,
    Go,
}

impl Language {
    /// The languages the code panel offers.
    pub const SHOWN: [Language; 3] = [Language::TypeScript, Language::Python, Language::Go];

    #[cfg_attr(not(test), allow(dead_code))]
    pub const ALL: [Language; 4] = [
        Language::TypeScript,
        Language::Python,
        Language::Rust,
        Language::Go,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Language::TypeScript => "TypeScript",
            Language::Python => "Python",
            Language::Rust => "Rust",
            Language::Go => "Go",
        }
    }

    /// How to add the SDK to a project.
    pub fn install(self) -> &'static str {
        match self {
            Language::TypeScript => "npm install spider-browser",
            Language::Python => "pip install spider-browser",
            Language::Rust => "cargo add spider-browser",
            Language::Go => "go get github.com/spider-rs/spider-browser/go",
        }
    }
}

/// `text` between double quotes, safe to paste into any of the four languages.
fn quoted(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars().filter(|c| !c.is_control()) {
        if matches!(c, '"' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    out
}

/// The choices that differ from the SDK's own defaults.
struct Chosen {
    browser: Option<&'static str>,
    stealth: Option<u8>,
    country: Option<String>,
    captcha: Option<&'static str>,
    record: bool,
}

impl Chosen {
    fn of(options: &SessionOptions) -> Self {
        let country = options
            .country
            .as_deref()
            .map(|code| {
                code.chars()
                    .filter(char::is_ascii_alphanumeric)
                    .map(|c| c.to_ascii_uppercase())
                    .collect::<String>()
            })
            .filter(|code| !code.is_empty());
        Self {
            browser: (options.browser != Browser::Auto).then(|| options.browser.as_str()),
            stealth: (options.stealth > 0).then_some(options.stealth.min(3)),
            country,
            captcha: (options.captcha != Captcha::Solve).then(|| options.captcha.as_str()),
            record: options.record,
        }
    }

    /// One line for each choice, in a fixed order. `text` writes a line for a choice
    /// that is a string, `number` for the stealth level, and `record` is the whole
    /// line that turns recording on.
    fn lines(
        &self,
        text: impl Fn(&str, &str) -> String,
        number: impl Fn(u8) -> String,
        record: &str,
    ) -> Vec<String> {
        let mut lines = Vec::new();
        if let Some(browser) = self.browser {
            lines.push(text("browser", &quoted(browser)));
        }
        if let Some(stealth) = self.stealth {
            lines.push(number(stealth));
        }
        if let Some(country) = &self.country {
            lines.push(text("country", &quoted(country)));
        }
        if let Some(captcha) = self.captcha {
            lines.push(text("captcha", &quoted(captcha)));
        }
        if self.record {
            lines.push(record.to_owned());
        }
        lines
    }
}

/// The address to load: the page the session is on, else the one it was opened
/// with, else an example.
fn target<'a>(options: &'a SessionOptions, address: &'a str) -> &'a str {
    let opened_with = options.url.as_deref().unwrap_or_default();
    [address, opened_with]
        .into_iter()
        .map(str::trim)
        .find(|a| !a.is_empty() && *a != "about:blank")
        .unwrap_or(EXAMPLE)
}

/// Code that opens a session with the same choices and loads the same page.
pub fn snippet(language: Language, options: &SessionOptions, address: &str) -> String {
    let chosen = Chosen::of(options);
    let url = quoted(target(options, address));
    match language {
        Language::TypeScript => typescript(&chosen, &url),
        Language::Python => python(&chosen, &url),
        Language::Rust => rust(&chosen, &url),
        Language::Go => go(&chosen, &url),
    }
}

fn typescript(chosen: &Chosen, url: &str) -> String {
    let mut fields = vec!["  apiKey: process.env.SPIDER_API_KEY!,".to_owned()];
    fields.extend(chosen.lines(
        |name, value| format!("  {name}: {value},"),
        |level| format!("  stealth: {level},"),
        "  record: true,",
    ));
    let fields = fields.join("\n");
    [
        "import { SpiderBrowser } from \"spider-browser\";",
        "",
        "const browser = new SpiderBrowser({",
        &fields,
        "});",
        "await browser.init();",
        "",
        &format!("await browser.page.goto({url});"),
        "const html = await browser.page.content();",
        "console.log(html.length);",
        "",
        "await browser.close();",
        "",
    ]
    .join("\n")
}

fn python(chosen: &Chosen, url: &str) -> String {
    let mut fields = vec!["        api_key=os.environ[\"SPIDER_API_KEY\"],".to_owned()];
    fields.extend(chosen.lines(
        |name, value| format!("        {name}={value},"),
        |level| format!("        stealth={level},"),
        "        record=True,",
    ));
    let fields = fields.join("\n");
    [
        "import asyncio",
        "import os",
        "",
        "from spider_browser import SpiderBrowser, SpiderBrowserOptions",
        "",
        "",
        "async def main():",
        "    options = SpiderBrowserOptions(",
        &fields,
        "    )",
        "    async with SpiderBrowser(options) as browser:",
        &format!("        await browser.page.goto({url})"),
        "        html = await browser.page.content()",
        "        print(len(html))",
        "",
        "",
        "asyncio.run(main())",
        "",
    ]
    .join("\n")
}

fn rust(chosen: &Chosen, url: &str) -> String {
    let mut fields = vec!["        api_key: std::env::var(\"SPIDER_API_KEY\")?,".to_owned()];
    fields.extend(chosen.lines(
        |name, value| format!("        {name}: Some({value}.into()),"),
        |level| format!("        stealth: Some({level}),"),
        "        record: Some(true),",
    ));
    let fields = fields.join("\n");
    [
        "use spider_browser::{SpiderBrowser, SpiderBrowserOptions};",
        "",
        "#[tokio::main]",
        "async fn main() -> Result<(), Box<dyn std::error::Error>> {",
        "    let browser = SpiderBrowser::new(SpiderBrowserOptions {",
        &fields,
        "        ..Default::default()",
        "    });",
        "    browser.init().await?;",
        "",
        &format!("    browser.page().goto({url}).await?;"),
        "    let html = browser.page().content().await?;",
        "    println!(\"{}\", html.len());",
        "",
        "    browser.close().await?;",
        "    Ok(())",
        "}",
        "",
    ]
    .join("\n")
}

fn go(chosen: &Chosen, url: &str) -> String {
    let title = |name: &str| {
        let mut letters = name.chars();
        letters.next().map_or_else(String::new, |first| {
            first.to_ascii_uppercase().to_string() + letters.as_str()
        })
    };
    let mut fields = vec!["\t\tAPIKey: os.Getenv(\"SPIDER_API_KEY\"),".to_owned()];
    fields.extend(chosen.lines(
        |name, value| format!("\t\t{}: {value},", title(name)),
        |level| format!("\t\tStealth: {level},"),
        "\t\tRecord: true,",
    ));
    let fields = fields.join("\n");
    [
        "package main",
        "",
        "import (",
        "\t\"fmt\"",
        "\t\"os\"",
        "",
        "\tspiderbrowser \"github.com/spider-rs/spider-browser/go\"",
        ")",
        "",
        "func main() {",
        "\tbrowser := spiderbrowser.New(spiderbrowser.SpiderBrowserOptions{",
        &fields,
        "\t})",
        "\tif err := browser.Init(); err != nil {",
        "\t\tpanic(err)",
        "\t}",
        "\tdefer browser.Close()",
        "",
        &format!("\tif err := browser.Page().Goto({url}); err != nil {{"),
        "\t\tpanic(err)",
        "\t}",
        "\thtml, err := browser.Page().Content(0, 0)",
        "\tif err != nil {",
        "\t\tpanic(err)",
        "\t}",
        "\tfmt.Println(len(html))",
        "}",
        "",
    ]
    .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn every(options: &SessionOptions, address: &str) -> Vec<(Language, String)> {
        Language::ALL
            .into_iter()
            .map(|language| (language, snippet(language, options, address)))
            .collect()
    }

    fn busy() -> SessionOptions {
        SessionOptions {
            url: Some("https://opened.example".into()),
            browser: Browser::Firefox,
            stealth: 2,
            country: Some("gb".into()),
            captcha: Captcha::Detect,
            record: true,
            ..SessionOptions::default()
        }
    }

    #[test]
    fn every_snippet_reads_the_key_from_the_environment() {
        // The generator takes no key, so the most a snippet can hold is the name of
        // the variable. Nothing shaped like a key may appear either.
        for options in [SessionOptions::default(), busy()] {
            for (language, code) in every(&options, "https://example.org/page") {
                assert!(code.contains("SPIDER_API_KEY"), "{language:?}");
                assert!(!code.contains("sk-"), "{language:?}");
                assert!(!code.contains("Bearer"), "{language:?}");
            }
        }
    }

    #[test]
    fn the_plain_session_names_no_options() {
        for (language, code) in every(&SessionOptions::default(), "") {
            assert!(code.contains("\"https://example.com\""), "{language:?}");
            for word in ["stealth", "country", "captcha", "record", "firefox"] {
                assert!(
                    !code.to_ascii_lowercase().contains(word),
                    "{language:?} names {word}"
                );
            }
        }
    }

    #[test]
    fn chosen_options_are_written_in_each_language() {
        let code = |language| snippet(language, &busy(), "https://now.example/a");
        let ts = code(Language::TypeScript);
        assert!(ts.contains("\n  browser: \"firefox\",\n"));
        assert!(ts.contains("\n  stealth: 2,\n"));
        assert!(ts.contains("\n  country: \"GB\",\n"));
        assert!(ts.contains("\n  captcha: \"detect\",\n"));
        assert!(ts.contains("\n  record: true,\n"));
        assert!(ts.contains("goto(\"https://now.example/a\")"));
        let py = code(Language::Python);
        assert!(py.contains("        browser=\"firefox\",\n"));
        assert!(py.contains("        stealth=2,\n"));
        assert!(py.contains("        country=\"GB\",\n"));
        assert!(py.contains("        record=True,\n"));
        let rs = code(Language::Rust);
        assert!(rs.contains("        browser: Some(\"firefox\".into()),\n"));
        assert!(rs.contains("        stealth: Some(2),\n"));
        assert!(rs.contains("        captcha: Some(\"detect\".into()),\n"));
        assert!(rs.contains("        record: Some(true),\n"));
        let go = code(Language::Go);
        assert!(go.contains("\t\tBrowser: \"firefox\",\n"));
        assert!(go.contains("\t\tStealth: 2,\n"));
        assert!(go.contains("\t\tCountry: \"GB\",\n"));
        assert!(go.contains("\t\tCaptcha: \"detect\",\n"));
        assert!(go.contains("\t\tRecord: true,\n"));
    }

    #[test]
    fn the_address_is_the_page_now_then_the_first_page() {
        let options = busy();
        let go = |address| snippet(Language::Go, &options, address);
        assert!(go("https://now.example").contains("\"https://now.example\""));
        assert!(go("").contains("\"https://opened.example\""));
        assert!(go("about:blank").contains("\"https://opened.example\""));
    }

    #[test]
    fn an_address_cannot_break_out_of_its_string() {
        let address = "https://example.com/\"); evil(\"\\\n";
        for (language, code) in every(&SessionOptions::default(), address) {
            assert!(
                code.contains(r#"("https://example.com/\"); evil(\"\\")"#),
                "{language:?}: {code}"
            );
        }
    }

    #[test]
    fn a_stealth_level_past_the_top_is_held_at_three() {
        let options = SessionOptions {
            stealth: 9,
            ..SessionOptions::default()
        };
        assert!(snippet(Language::TypeScript, &options, "").contains("stealth: 3,"));
    }
}
