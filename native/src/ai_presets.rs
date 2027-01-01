//! What an AI provider can be set up as, as Settings' AI tab offers it (`PRESETS` in `wc/ai-settings.js`): each choice's
//! kind, what the user is asked for, and the steps that get it ready, with the rules that read the fields typed in
//! (`otherServer`, `portOf`, `azureUrl`, `bedrockUrl`, `vertexUrl`) and read back which choice a saved provider was
//! made with (`presetOf`). The backend keeps no preset, so these must read what the web tab writes and the reverse.

use serde_json::Value;

pub const YES: &str = "Yes";
pub const NO: &str = "No";
pub const HERE: &str = "This computer";
pub const ELSEWHERE: &str = "Another computer";

pub const GROUPS: [(&str, &str); 5] = [
    ("subscription", "With a subscription you already have"),
    ("local", "Free, on your computer"),
    ("key", "Pay for what you use, with an API key"),
    ("cloud", "Through your company's cloud"),
    ("advanced", "Advanced"),
];

/// Claude Code's models, each always its newest of its kind.
pub const CLAUDE_MODELS: [(&str, &str, &str); 3] = [
    ("sonnet", "Claude Sonnet", "Fast and capable. A good choice for most drafts."),
    ("opus", "Claude Opus", "The most capable, for reviews and harder work. Slower, and uses more of your plan's limits."),
    ("haiku", "Claude Haiku", "The fastest and lightest, for short drafts such as commit messages."),
];
/// Claude Code may read the project, never change it: its tools are an allow-list.
const CLAUDE_READ_TOOLS: &str = "Read,Grep,Glob";
/// Only the user's own settings, no MCP servers, the default permission mode.
const CLAUDE_ISOLATED: &str = "--setting-sources user --strict-mcp-config --permission-mode default";
/// Tools installed into ~/.local/bin, which PowerShell's PATH may not have.
const USER_BIN: &str = "$env:PATH += [IO.Path]::PathSeparator + (Join-Path $HOME '.local' 'bin')";

/// A setup step's command.
#[derive(Clone, Copy)]
pub enum Cmd {
    None,
    /// The same on every system.
    Text(&'static str),
    /// A tool in ~/.local/bin, which is added to the PATH first.
    Bin(&'static str),
    /// For Linux and macOS, and for Windows.
    Os(&'static str, &'static str),
    /// `ollama pull` of the model typed in.
    Pull,
}

/// One step: what to do, its command (run in Terminals, named `name`), a site to open, and a value typed first.
#[derive(Clone, Copy)]
pub struct Step {
    pub text: &'static str,
    pub cmd: Cmd,
    pub url: Option<&'static str>,
    pub name: &'static str,
    pub input: Option<(&'static str, &'static str)>,
}

const fn say(text: &'static str) -> Step {
    Step { text, cmd: Cmd::None, url: None, name: "AI Setup", input: None }
}
const fn site(text: &'static str, url: &'static str) -> Step {
    Step { text, cmd: Cmd::None, url: Some(url), name: "AI Setup", input: None }
}
const fn run(text: &'static str, cmd: Cmd, url: Option<&'static str>, name: &'static str) -> Step {
    Step { text, cmd, url, name, input: None }
}
const PASTE_KEY: Step = say("Paste the key below, then Save. Its models are listed, and you can Test.");
/// What signs in to Claude Code, and its terminal's name.
const CLAUDE_SIGN_IN: Cmd = Cmd::Bin("claude auth login");
const CLAUDE_SIGN_IN_NAME: &str = "Sign in to Claude Code";
const CHOOSE_MODELS: Step = say("Choose the models you want below, then Save and Test.");

impl Step {
    /// The command Run runs, on Windows or not, with the value typed (or the input's own when empty).
    pub fn command(&self, windows: bool, typed: Option<&str>) -> Option<String> {
        match self.cmd {
            Cmd::None => None,
            Cmd::Text(text) => Some(text.to_string()),
            Cmd::Bin(text) => Some(format!("{USER_BIN}\n{text}")),
            Cmd::Os(unix, win) => Some(String::from(if windows { win } else { unix })),
            Cmd::Pull => {
                let model = typed.map(str::trim).filter(|t| !t.is_empty()).or(self.input.map(|i| i.1)).unwrap_or_default();
                Some(format!("ollama pull {}", taskproxy::common::powershell_quoted(model)))
            }
        }
    }

    /// What its site's button says.
    pub fn site_label(&self) -> Option<String> {
        let url = self.url?;
        Some(if url.contains("/docs/") {
            String::from("Open the setup guide")
        } else if url.contains("/library") {
            String::from("See the models")
        } else {
            let host = url::Url::parse(url).ok().and_then(|u| u.host_str().map(String::from)).unwrap_or_default();
            format!("Open {}", host.strip_prefix("www.").unwrap_or(&host))
        })
    }
}

/// The terminal and command that sign in to Claude Code, as its setup step runs them.
pub fn claude_sign_in() -> (&'static str, String) {
    let step = run("", CLAUDE_SIGN_IN, None, CLAUDE_SIGN_IN_NAME);
    (step.name, step.command(cfg!(windows), None).unwrap_or_default())
}

pub struct Preset {
    pub key: &'static str,
    pub group: &'static str,
    pub title: &'static str,
    pub name: &'static str,
    pub about: &'static str,
    /// The kind services/ai.rs knows: openAi, anthropic, bedrock, vertex, command or computer.
    pub kind: &'static str,
    pub command: Option<&'static str>,
    pub url: Option<&'static str>,
    pub port: Option<u16>,
    pub needs_key: bool,
    pub models: &'static [(&'static str, &'static str)],
    pub models_help: Option<&'static str>,
    pub steps: &'static [Step],
    /// The most characters a new provider's models send on Windows, which passes about 32,000 to a program.
    pub windows_max_chars: Option<u64>,
}

const fn base(key: &'static str, group: &'static str, title: &'static str, name: &'static str, about: &'static str, kind: &'static str, steps: &'static [Step]) -> Preset {
    Preset { key, group, title, name, about, kind, command: None, url: None, port: None, needs_key: false, models: &[], models_help: None, steps, windows_max_chars: None }
}
const fn keyed(key: &'static str, title: &'static str, name: &'static str, about: &'static str, url: &'static str, steps: &'static [Step]) -> Preset {
    Preset { url: Some(url), needs_key: true, ..base(key, "key", title, name, about, "openAi", steps) }
}

pub const PRESETS: &[Preset] = &[
    base("claude", "subscription", "Claude Code, with a Claude subscription", "Claude Code", "Uses the Claude Pro or Max plan you already have, through Claude Code on this computer. No API key, and nothing extra to pay.", "command", &[
        run("Install Claude Code, the command-line tool your Claude plan works with. Run installs it, on any Linux, macOS, or Windows, and you can watch it in Terminals.", Cmd::Os("bash -c 'curl -fsSL https://claude.ai/install.sh | bash'", "irm https://claude.ai/install.ps1 | iex"), Some("https://code.claude.com/docs/en/setup"), "Install Claude Code"),
        run("Sign in, and again whenever a draft says Claude Code isn't signed in. Run starts the sign-in in Terminals: follow it in the browser it opens.", CLAUDE_SIGN_IN, None, CLAUDE_SIGN_IN_NAME),
        CHOOSE_MODELS,
    ]),
    Preset {
        command: Some("codex exec --sandbox read-only --skip-git-repo-check --ephemeral --ignore-user-config --ignore-rules -m {model} -"),
        models: &[("gpt-6.2-sol", "GPT-6.2 Sol"), ("gpt-6.2-astra", "GPT-6.2 Astra"), ("gpt-6.1-terra", "GPT-6.1 Terra")],
        models_help: Some("Sol is for everyday writing, Astra the most capable, and Terra the fastest. Add any model Codex offers."),
        ..base("codex", "subscription", "Codex, with a ChatGPT plan", "Codex", "Uses the ChatGPT Plus, Pro, Business, or Enterprise plan you already have, through OpenAI's Codex on this computer. No API key, and nothing extra to pay. It can read files in the project to understand what changed, and what it reads is sent to OpenAI, but it can never change them from here.", "command", &[
            run("Install Codex. Run installs it, on Linux, macOS, or Windows, and you can watch it in Terminals.", Cmd::Os("$env:CODEX_NON_INTERACTIVE = '1'\ncurl -fsSL https://chatgpt.com/codex/install.sh | sh", "$env:CODEX_NON_INTERACTIVE = '1'\nirm https://chatgpt.com/codex/install.ps1 | iex"), Some("https://learn.chatgpt.com/docs/auth"), "Install Codex"),
            run("Sign in once. Run starts Codex's sign-in in Terminals: choose Sign in with ChatGPT in the browser it opens.", Cmd::Bin("codex login"), None, "Sign in to Codex"),
            CHOOSE_MODELS,
        ])
    },
    Preset {
        command: Some("copilot -s --no-color --no-ask-user --no-custom-instructions --disable-builtin-mcps --no-auto-update --available-tools=\"view,glob,grep\" --model {model}"),
        models: &[("auto", "Copilot chooses"), ("claude-sonnet-4.5", "Claude Sonnet 4.5"), ("gpt-5.3-codex", "GPT-5.3 Codex")],
        models_help: Some("Copilot chooses picks a model for each request. Type /model in the Copilot CLI to see the others your plan has, and add them here."),
        ..base("copilot", "subscription", "GitHub Copilot, with a Copilot plan", "GitHub Copilot", "Uses the GitHub Copilot plan you already have, through the Copilot CLI on this computer. No API key, and each request counts toward your plan's requests. It can read files in the project, and what it reads is sent to GitHub, but it can only use its tools that read.", "command", &[
            run("Install the Copilot CLI. Run installs it, on Linux, macOS, or Windows, and you can watch it in Terminals.", Cmd::Os("curl -fsSL https://gh.io/copilot-install | bash", "winget install GitHub.Copilot"), Some("https://docs.github.com/en/copilot/how-tos/copilot-cli"), "Install the Copilot CLI"),
            run("Sign in once. Run starts the sign-in in Terminals: follow it in the browser it opens.", Cmd::Bin("copilot login"), None, "Sign in to GitHub Copilot"),
            CHOOSE_MODELS,
        ])
    },
    Preset {
        command: Some("agent -p --mode ask --output-format text --trust --model {model} ([Console]::In.ReadToEnd())"),
        models: &[("auto", "Cursor chooses"), ("gpt-5", "GPT-5")],
        models_help: Some("Add any model your Cursor plan has, by the name Cursor uses for it."),
        windows_max_chars: Some(28000),
        ..base("cursor", "subscription", "Cursor, with a Cursor plan", "Cursor", "Uses the Cursor plan you already have, through Cursor's command-line agent on this computer. It runs in Cursor's Ask mode, which reads the project without changing it, and what it reads is sent to Cursor. It does load the project's own Cursor rules.", "command", &[
            run("Install Cursor's command line. Run installs it, on Linux, macOS, or Windows, and you can watch it in Terminals.", Cmd::Os("curl https://cursor.com/install -fsS | bash", "irm 'https://cursor.com/install?win32=true' | iex"), Some("https://cursor.com/docs/cli/overview"), "Install Cursor's command line"),
            run("Sign in once. Run starts the sign-in in Terminals: follow it in the browser it opens.", Cmd::Bin("agent login"), None, "Sign in to Cursor"),
            CHOOSE_MODELS,
        ])
    },
    Preset {
        command: Some("qwen --approval-mode plan -o text -m {model}"),
        models: &[("qwen3-coder-plus", "Qwen3 Coder Plus"), ("qwen3.8-max", "Qwen3.8 Max")],
        models_help: Some("Add any model your Qwen plan has."),
        ..base("qwen", "subscription", "Qwen Code, with a Qwen plan", "Qwen Code", "Uses your Qwen account through Qwen Code on this computer. It runs in plan mode, which can read the project but never change it or run commands, and what it reads is sent to Qwen.", "command", &[
            run("Install Qwen Code. Run installs it, on Linux, macOS, or Windows, and you can watch it in Terminals.", Cmd::Os("curl -fsSL https://qwen-code-assets.oss-cn-hangzhou.aliyuncs.com/installation/install-qwen-standalone.sh | bash", "irm https://qwen-code-assets.oss-cn-hangzhou.aliyuncs.com/installation/install-qwen-standalone.ps1 | iex"), Some("https://qwenlm.github.io/qwen-code-docs/en/users/configuration/auth/"), "Install Qwen Code"),
            run("Sign in once. Run starts Qwen Code in Terminals: type /auth, choose your Qwen account, sign in in the browser it opens, then type /quit.", Cmd::Bin("qwen"), None, "Sign in to Qwen Code"),
            CHOOSE_MODELS,
        ])
    },
    Preset {
        port: Some(11434),
        ..base("ollama", "local", "Ollama, free models on your computer", "Ollama", "Runs open models such as Llama, Qwen, and Gemma on your own computer, so nothing you send leaves it. Free, but slower than the paid services unless you have a strong graphics card.", "openAi", &[
            site("Install Ollama.", "https://ollama.com/download"),
            Step { text: "Download a model. qwen2.5-coder is good with code, or type the name of any model in Ollama's library. Run downloads it in Terminals.", cmd: Cmd::Pull, url: Some("https://ollama.com/library"), name: "Download an Ollama model", input: Some(("Model", "qwen2.5-coder")) },
            say("Save, and the models you have downloaded are listed below. Then Test."),
        ])
    },
    Preset {
        port: Some(1234),
        ..base("lmstudio", "local", "LM Studio, free models on your computer", "LM Studio", "An app for finding, downloading, and running open models on your own computer, so nothing you send leaves it. Free.", "openAi", &[
            site("Install LM Studio, open it, and download a model from its Discover tab.", "https://lmstudio.ai"),
            say("In its Developer tab, turn on Start Server (its Status shows Running)."),
            say("Save, and the models you have downloaded are listed below. Then Test."),
        ])
    },
    keyed("openai", "OpenAI API key (GPT models)", "OpenAI", "OpenAI's models through an API key. You pay OpenAI for what you use, separately from a ChatGPT subscription.", "https://api.openai.com/v1", &[
        site("Sign in to OpenAI's platform, add a payment method, and create an API key.", "https://platform.openai.com/api-keys"),
        PASTE_KEY,
    ]),
    Preset {
        needs_key: true,
        ..base("anthropic", "key", "Anthropic API key (Claude models)", "Claude API", "Claude through an API key. You pay Anthropic for what you use, separately from a Claude subscription. With a Claude subscription, choose Claude Code instead.", "anthropic", &[
            site("Sign in to the Claude Console, add credits, and create an API key.", "https://console.anthropic.com/settings/keys"),
            PASTE_KEY,
        ])
    },
    keyed("gemini", "Google Gemini API key", "Gemini", "Google's Gemini models through an API key from Google AI Studio. Some models are free to use within limits, but Google may use what is sent on the free tier to improve its products.", "https://generativelanguage.googleapis.com/v1beta/openai", &[site("Sign in to Google AI Studio and create an API key.", "https://aistudio.google.com/apikey"), PASTE_KEY]),
    keyed("mistral", "Mistral API key", "Mistral", "Mistral's models, such as Mistral Large and Codestral, through an API key. A free plan lets you try them.", "https://api.mistral.ai/v1", &[site("Sign in to Mistral's console and create an API key.", "https://console.mistral.ai/api-keys"), PASTE_KEY]),
    keyed("xai", "xAI API key (Grok models)", "xAI", "xAI's Grok models through an API key. You pay xAI for what you use.", "https://api.x.ai/v1", &[site("Sign in to the xAI console and create an API key.", "https://console.x.ai"), PASTE_KEY]),
    keyed("deepseek", "DeepSeek API key", "DeepSeek", "DeepSeek's models, strong at code and low in cost, through an API key. You pay DeepSeek for what you use.", "https://api.deepseek.com", &[site("Sign in to DeepSeek's platform and create an API key.", "https://platform.deepseek.com/api_keys"), PASTE_KEY]),
    keyed("groq", "Groq API key (very fast open models)", "Groq", "Open models such as gpt-oss and Llama, answered very quickly, through an API key. A free tier lets you try them.", "https://api.groq.com/openai/v1", &[site("Sign in to the Groq console and create an API key.", "https://console.groq.com/keys"), PASTE_KEY]),
    keyed("cerebras", "Cerebras API key (very fast open models)", "Cerebras", "Open models such as gpt-oss and Qwen, answered very quickly, through an API key. A free tier lets you try them, with less context.", "https://api.cerebras.ai/v1", &[site("Sign in to Cerebras Cloud and create an API key.", "https://cloud.cerebras.ai"), PASTE_KEY]),
    keyed("together", "Together AI API key (open models)", "Together AI", "Many open models, such as DeepSeek, Qwen, GLM, and gpt-oss, through one API key. You pay Together for what you use.", "https://api.together.ai/v1", &[site("Sign in to Together AI and create an API key.", "https://api.together.ai/settings/api-keys"), PASTE_KEY]),
    keyed("fireworks", "Fireworks AI API key (open models)", "Fireworks AI", "Many open models, such as Kimi, DeepSeek, and Qwen, through one API key. You pay Fireworks for what you use.", "https://api.fireworks.ai/inference/v1", &[site("Sign in to Fireworks AI and create an API key.", "https://app.fireworks.ai/settings/users/api-keys"), PASTE_KEY]),
    keyed("openrouter", "OpenRouter API key (many models)", "OpenRouter", "One API key for models from many companies, some of them free. You pay OpenRouter for what you use.", "https://openrouter.ai/api/v1", &[site("Sign in to OpenRouter and create an API key.", "https://openrouter.ai/settings/keys"), PASTE_KEY]),
    Preset {
        needs_key: true,
        ..base("azure", "cloud", "Azure OpenAI or Azure AI Foundry", "Azure OpenAI", "Models your company has deployed in Azure, such as GPT models, through the deployment's endpoint and key. What you send stays within your company's Azure agreement.", "openAi", &[
            site("In the Azure portal, open the Azure OpenAI or Foundry resource. Its Keys and Endpoint page has the endpoint and a key, and its deployments are listed in Azure AI Foundry.", "https://ai.azure.com"),
            say("Paste the endpoint and key below, and add each deployment by its name. Then Save and Test."),
        ])
    },
    Preset {
        needs_key: true,
        ..base("bedrock", "cloud", "AWS Bedrock", "AWS Bedrock", "Models in your company's AWS account, such as Claude, Llama, Nova, and Mistral, through a Bedrock API key. What you send stays within your company's AWS agreement.", "bedrock", &[
            site("In the AWS console, open Amazon Bedrock, choose API keys, and create one. A short-term key lasts up to 12 hours, and a long-term key until the date you choose. Turn on access to the models you want under Model access.", "https://console.aws.amazon.com/bedrock/home#/api-keys"),
            say("Type the region the key is for, paste the key below, then Save. Its models are listed, and you can Test."),
        ])
    },
    Preset {
        models: &[("google/gemini-3.5-flash", "Gemini 3.5 Flash"), ("claude-sonnet-5-5", "Claude Sonnet 5.5")],
        models_help: Some("Gemini models start with google/, and Claude models with claude-. Claude models must be turned on in Model Garden first."),
        ..base("vertex", "cloud", "Google Vertex AI", "Vertex AI", "Gemini and Claude models in your company's Google Cloud project, signed in with the Google Cloud CLI. What you send stays within your company's Google Cloud agreement.", "vertex", &[
            site("Install the Google Cloud CLI.", "https://cloud.google.com/sdk/docs/install"),
            run("Sign in once. Run starts the sign-in in Terminals: follow it in the browser it opens. Task Proxy then gets a new access token from it each hour.", Cmd::Text("gcloud auth login"), None, "Sign in to Google Cloud"),
            say("Type the project ID and location below, choose the models you want, then Save and Test."),
        ])
    },
    base("server", "advanced", "Another OpenAI-compatible server (advanced)", "", "Any server that answers like OpenAI's chat completions, such as vLLM, llama.cpp's server, Groq, or one at your work.", "openAi", &[
        say("Type the server's address, ending where /chat/completions would go on, such as https://example.com/v1, and its API key if it needs one."),
        say("Save, and its models are listed below. Then Test."),
    ]),
    base("computer", "advanced", "A provider on another of your computers", "", "Writes with an AI provider set up on another of your computers running Task Proxy, such as its Ollama, through Remote Connections. What's sent goes to that computer, which asks its own provider; its keys never leave it.", "computer", &[
        say("Connect to the computer in Tools, Account, under Remote Connections, Your Computers. It must let this computer Work there."),
        say("Choose the computer and its provider below, then Save. Its models are listed, and you can Test."),
    ]),
    base("command", "advanced", "Another command (advanced)", "", "Any program that reads a request and prints its answer, such as another AI tool's command line or your own script.", "command", &[
        say("Type the command. It runs in PowerShell in the project's folder, with the request on its input, and what it prints is the draft. {model} is replaced by the model chosen."),
        say("Add each model with the name to show and the value that replaces {model}. Then Save and Test."),
    ]),
];

pub fn preset(key: &str) -> Option<&'static Preset> {
    PRESETS.iter().find(|p| p.key == key)
}

/// Whether Claude Code's command, as this tab writes it, may look at the project; None when typed some other way.
pub fn claude_reads(command: &str) -> Option<bool> {
    static RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r#"^claude\s+-p\s+--setting-sources\s+user\s+--strict-mcp-config\s+--permission-mode\s+default\s+--model\s+\{model\}\s+--tools\s+"(Read,Grep,Glob|)"$"#).expect("pattern"));
    let re = &*RE;
    re.captures(command.trim()).map(|c| !c[1].is_empty())
}

/// Claude Code's command: the tools go last, so a PowerShell that drops an empty argument leaves --tools refused.
pub fn claude_command(reads: bool) -> String {
    format!("claude -p {CLAUDE_ISOLATED} --model {{model}} --tools \"{}\"", if reads { CLAUDE_READ_TOOLS } else { "" })
}

pub fn server_url(host: &str, port: u16) -> String {
    format!("http://{}:{port}/v1", if host.is_empty() { "localhost" } else { host })
}

pub fn is_local_host(host: &str) -> bool {
    matches!(host, "localhost" | "127.0.0.1" | "[::1]" | "::1")
}

/// A port typed in, or the usual one when empty.
pub fn port_of(typed: &str, usual: u16) -> Result<u16, String> {
    let text = typed.trim();
    if text.is_empty() {
        return Ok(usual);
    }
    match text.parse::<u32>() {
        Ok(port) if (1..=65535).contains(&port) => Ok(port as u16),
        _ => Err(format!("\"{text}\" isn't a port. A port is a whole number from 1 to 65535, such as {usual}.")),
    }
}

/// The address of a server on another computer from what was typed for it: a name or IP address, which may come with
/// a scheme, a port or a path, as when an address is pasted. A bare IPv6 address is bracketed.
pub fn other_server(typed: &str, port: u16) -> Result<String, String> {
    let text = typed.trim();
    static SCHEME: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"(?i)^[a-z][a-z0-9+.-]*://").expect("pattern"));
    static PORT: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"^(?:\[[^\]]*\]|[^:]*):(\d+)$").expect("pattern"));
    let scheme = &*SCHEME;
    let rest = scheme.replace(text, "");
    let mut host = rest.split(['/', '?', '#']).next().unwrap_or_default().to_string();
    if host.is_empty() {
        return Err(String::from("Type the other computer's name or IP address, or choose This computer."));
    }
    if !host.starts_with('[') && host.matches(':').count() > 1 {
        host = format!("[{host}]");
    }
    let not_one = || format!("\"{text}\" isn't an address. Type the other computer's name, such as my-pc.local, or its IP address, such as 192.168.1.20.");
    let url = url::Url::parse(&format!("http://{host}")).map_err(|_| not_one())?;
    let name = url.host_str().unwrap_or_default().to_string();
    if !url.username().is_empty() || url.password().is_some() || name.is_empty() {
        return Err(not_one());
    }
    let typed_port = PORT.captures(&host).map(|c| c[1].to_string());
    if let Some(typed_port) = typed_port
        && typed_port.parse::<u32>().ok() != Some(u32::from(port))
    {
        return Err(format!("The address says port {typed_port}, but Port says {port}. Take the port off the address, or set Port to {typed_port}."));
    }
    Ok(server_url(&name, port))
}

/// Azure OpenAI and Azure AI Foundry hosts, as is_azure_host in services/ai.rs.
pub fn is_azure_host(host: &str) -> bool {
    [".openai.azure.com", ".services.ai.azure.com", ".cognitiveservices.azure.com"].iter().any(|end| host.ends_with(end))
}

/// An Azure endpoint as the portal shows it, or just the resource's name, as the address of its v1 API.
pub fn azure_url(typed: &str) -> Result<String, String> {
    let text = typed.trim();
    if text.is_empty() {
        return Err(String::from("Type the endpoint from the resource's Keys and Endpoint page."));
    }
    static NAME: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"(?i)^[a-z0-9][a-z0-9-]*$").expect("pattern"));
    static SCHEME: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"(?i)^[a-z]+://").expect("pattern"));
    if NAME.is_match(text) {
        return Ok(format!("https://{}.openai.azure.com/openai/v1", text.to_lowercase()));
    }
    let full = if SCHEME.is_match(text) { text.to_string() } else { format!("https://{text}") };
    match url::Url::parse(&full) {
        Ok(url) if url.scheme() == "https" && url.host_str().is_some_and(is_azure_host) => Ok(format!("https://{}/openai/v1", url.host_str().unwrap_or_default())),
        _ => Err(format!("\"{text}\" isn't an Azure endpoint. It looks like https://my-resource.openai.azure.com/.")),
    }
}

/// An AWS region as Bedrock's runtime address.
pub fn bedrock_url(typed: &str) -> Result<String, String> {
    let region = typed.trim().to_lowercase();
    static REGION: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"^[a-z]{2}(-[a-z]+)+-\d$").expect("pattern"));
    if !REGION.is_match(&region) {
        return Err(if region.is_empty() {
            String::from("Type the AWS region your key is for, such as us-east-1.")
        } else {
            format!("\"{region}\" isn't an AWS region. A region looks like us-east-1.")
        });
    }
    Ok(format!("https://bedrock-runtime.{region}.amazonaws.com"))
}

/// A Google Cloud project and location as Vertex AI's address.
pub fn vertex_url(project: &str, location: &str) -> Result<String, String> {
    let id = project.trim().to_lowercase();
    let typed = location.trim().to_lowercase();
    let place = if typed.is_empty() { "global" } else { typed.as_str() };
    static ID: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"^[a-z][a-z0-9-]{4,28}[a-z0-9]$").expect("pattern"));
    static PLACE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"^[a-z0-9-]+$").expect("pattern"));
    if !ID.is_match(&id) {
        return Err(if id.is_empty() {
            String::from("Type your Google Cloud project ID.")
        } else {
            format!("\"{id}\" isn't a Google Cloud project ID. A project ID is 6 to 30 lowercase letters, digits, and hyphens.")
        });
    }
    if !PLACE.is_match(place) {
        return Err(format!("\"{place}\" isn't a location. Use global, or a region such as us-central1."));
    }
    let host = if place == "global" { String::from("aiplatform.googleapis.com") } else { format!("{place}-aiplatform.googleapis.com") };
    Ok(format!("https://{host}/v1/projects/{id}/locations/{place}"))
}

/// Which choice a saved provider was set up with, read from what was saved.
pub fn preset_of(provider: &Value) -> &'static str {
    let text = |key: &str| provider[key].as_str().unwrap_or_default().trim().to_string();
    match provider["kind"].as_str().unwrap_or("openAi") {
        "anthropic" => return "anthropic",
        "bedrock" => return "bedrock",
        "vertex" => return "vertex",
        "computer" => return "computer",
        "command" => {
            let command = text("command");
            if claude_reads(&command).is_some() {
                return "claude";
            }
            return PRESETS.iter().find(|p| p.command == Some(command.as_str())).map(|p| p.key).unwrap_or("command");
        }
        _ => {}
    }
    let Ok(url) = url::Url::parse(&text("baseUrl")) else { return "server" };
    let host = url.host_str().unwrap_or_default();
    if let Some(known) = PRESETS.iter().find(|p| p.url.and_then(|u| url::Url::parse(u).ok()).is_some_and(|u| u.host_str() == Some(host))) {
        return known.key;
    }
    if url.scheme() == "https" && is_azure_host(host) {
        return "azure";
    }
    if url.scheme() == "http" && url.path().trim_end_matches('/') == "/v1" && url.query().is_none() && url.fragment().is_none() {
        let name = text("name").to_lowercase();
        for key in ["ollama", "lmstudio"] {
            let p = preset(key).expect("preset");
            if url.port() == p.port || name == p.name.to_lowercase() {
                return key;
            }
        }
    }
    "server"
}

/// The limits suggested for a model: the first suggestion with a part of its id, or the fallback.
pub fn suggested_limits(view: &Value, model: &str) -> (String, u64, u64) {
    let id = model.to_lowercase();
    let found = view["suggestions"].as_array().into_iter().flatten().find(|s| s["matches"].as_array().into_iter().flatten().filter_map(Value::as_str).any(|part| id.contains(part)));
    let chosen = found.unwrap_or(&view["fallback"]);
    (
        chosen["name"].as_str().unwrap_or("Other models").to_string(),
        chosen["timeoutSecs"].as_u64().unwrap_or(120),
        chosen["maxChars"].as_u64().unwrap_or(40000),
    )
}

/// The limits suggested for a model with what its provider says of its context: a model on Ollama whose context
/// length is known is suggested limits from it (`taskproxy::services::ollama`), others as `suggested_limits`.
pub fn suggested_for(view: &Value, model: &str, context: Option<u64>) -> (String, u64, u64) {
    match context {
        Some(tokens) => taskproxy::services::ollama::suggestion_for_context(tokens),
        None => suggested_limits(view, model),
    }
}

/// A limit typed in, as a whole number, or None when empty or not a positive number (its suggestion).
pub fn limit_of(text: &str) -> Option<u64> {
    let value: f64 = text.trim().parse().ok()?;
    (value.is_finite() && value > 0.0).then(|| value.round() as u64)
}

/// A number with thousands separated by commas, as the web tab shows them.
pub use taskproxy::common::thousands as grouped;

#[cfg(test)]
mod tests {
    use super::*;

    /// Every setup step runs in Proxy Terminal, inside Task Proxy, so setting up an AI provider needs no PowerShell.
    #[test]
    fn every_steps_command_runs_without_powershell() {
        for preset in PRESETS {
            for step in preset.steps {
                for windows in [true, false] {
                    let Some(command) = step.command(windows, None) else { continue };
                    if let Err(refused) = taskproxy::proxsh::translate::powershell(&command) {
                        panic!("{}, windows {windows}: {refused}\n{command}", preset.key);
                    }
                }
            }
        }
    }
    use serde_json::json;

    #[test]
    fn a_saved_provider_reads_back_as_the_choice_it_was_made_with() {
        assert_eq!(preset_of(&json!({ "kind": "command", "command": claude_command(true) })), "claude");
        assert_eq!(preset_of(&json!({ "kind": "command", "command": claude_command(false) })), "claude");
        assert_eq!(claude_reads(&claude_command(false)), Some(false));
        assert_eq!(preset_of(&json!({ "kind": "command", "command": preset("codex").unwrap().command.unwrap() })), "codex");
        assert_eq!(preset_of(&json!({ "kind": "command", "command": "my-ai {model}" })), "command");
        assert_eq!(preset_of(&json!({ "kind": "openAi", "baseUrl": "https://api.groq.com/openai/v1" })), "groq");
        assert_eq!(preset_of(&json!({ "kind": "openAi", "baseUrl": "http://localhost:11434/v1" })), "ollama");
        assert_eq!(preset_of(&json!({ "kind": "openAi", "baseUrl": "http://pc:9000/v1", "name": "LM Studio" })), "lmstudio");
        assert_eq!(preset_of(&json!({ "kind": "openAi", "baseUrl": "http://pc:9000/v1", "name": "Mine" })), "server");
        assert_eq!(preset_of(&json!({ "kind": "openAi", "baseUrl": "https://me.openai.azure.com/openai/v1" })), "azure");
        assert_eq!(preset_of(&json!({ "kind": "openAi", "baseUrl": "not an address" })), "server");
        assert_eq!(preset_of(&json!({ "kind": "bedrock" })), "bedrock");
    }

    #[test]
    fn addresses_typed_in_are_read_as_the_web_tab_reads_them() {
        assert_eq!(other_server("my-pc.local", 11434).unwrap(), "http://my-pc.local:11434/v1");
        assert_eq!(other_server("http://192.168.1.20:11434/v1", 11434).unwrap(), "http://192.168.1.20:11434/v1");
        assert_eq!(other_server("fe80::1", 1234).unwrap(), "http://[fe80::1]:1234/v1");
        assert!(other_server("pc:99", 11434).unwrap_err().contains("says port 99"));
        assert!(other_server("", 1).is_err());
        assert!(other_server("me@pc", 1).is_err());
        assert_eq!(port_of("", 1234), Ok(1234));
        assert!(port_of("70000", 1234).is_err());
        assert_eq!(azure_url("my-res").unwrap(), "https://my-res.openai.azure.com/openai/v1");
        assert_eq!(azure_url("https://x.services.ai.azure.com/").unwrap(), "https://x.services.ai.azure.com/openai/v1");
        assert!(azure_url("https://example.com").is_err());
        assert_eq!(bedrock_url("US-east-1").unwrap(), "https://bedrock-runtime.us-east-1.amazonaws.com");
        assert!(bedrock_url("east").is_err());
        assert_eq!(vertex_url("my-project", "").unwrap(), "https://aiplatform.googleapis.com/v1/projects/my-project/locations/global");
        assert_eq!(vertex_url("my-project", "us-central1").unwrap(), "https://us-central1-aiplatform.googleapis.com/v1/projects/my-project/locations/us-central1");
        assert!(vertex_url("x", "").is_err());
    }

    #[test]
    fn steps_limits_and_quoting_follow_the_web_tab() {
        let ollama = preset("ollama").unwrap();
        assert_eq!(ollama.steps[1].command(false, Some("llama3")).unwrap(), "ollama pull 'llama3'");
        assert_eq!(ollama.steps[1].command(false, Some(" ")).unwrap(), "ollama pull 'qwen2.5-coder'");
        assert_eq!(ollama.steps[1].command(false, Some("it's")).unwrap(), "ollama pull 'it''s'");
        let claude = preset("claude").unwrap();
        assert!(claude.steps[0].command(true, None).unwrap().starts_with("irm "));
        assert!(claude.steps[1].command(false, None).unwrap().ends_with("\nclaude auth login"));
        assert_eq!(claude.steps[0].site_label().unwrap(), "Open the setup guide");
        assert_eq!(preset("openai").unwrap().steps[0].site_label().unwrap(), "Open platform.openai.com");
        let view = json!({ "suggestions": [{ "matches": ["claude"], "name": "Claude", "timeoutSecs": 300, "maxChars": 400000 }], "fallback": { "name": "Other models", "timeoutSecs": 120, "maxChars": 40000 } });
        assert_eq!(suggested_limits(&view, "Claude-Opus").1, 300);
        assert_eq!(suggested_limits(&view, "llama").0, "Other models");
        let own = suggested_for(&view, "qwen2.5-coder:7b", Some(32768));
        assert_eq!((own.0.as_str(), own.2), ("Its own context (32K tokens, on your computer)", (32768 - 4096) * 3));
        assert_eq!(suggested_for(&view, "llama", None).0, "Other models");
        assert_eq!(limit_of(" 90.4 "), Some(90));
        assert_eq!(limit_of("-1"), None);
        assert_eq!(limit_of(""), None);
        assert_eq!(grouped(1234567), "1,234,567");
    }
}
