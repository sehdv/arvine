//! Opt-in shell snippets that report the working directory with OSC 7 at each prompt.
//! Printed only; arvine never edits a shell config file.

pub const SHELLS: [&str; 4] = ["bash", "zsh", "fish", "powershell"];

const BASH: &str = r##"__arvine_osc7() {
  local LC_ALL=C p c o= i
  p=$(cygpath -m "$PWD" 2>/dev/null) || p=$PWD
  case $p in [A-Za-z]:*) p=/$p ;; esac
  for ((i = 0; i < ${#p}; i++)); do
    c=${p:i:1}
    case $c in [a-zA-Z0-9/._~:-]) o+=$c ;; *) o+=$(printf '%%%02X' "'$c") ;; esac
  done
  printf '\e]7;file://%s%s\a' "${HOSTNAME:-}" "$o"
}
PROMPT_COMMAND="__arvine_osc7${PROMPT_COMMAND:+;$PROMPT_COMMAND}"
"##;

const ZSH: &str = r##"__arvine_osc7() {
  local LC_ALL=C p=$PWD c o= i
  for ((i = 1; i <= ${#p}; i++)); do
    c=${p[i]}
    case $c in [a-zA-Z0-9/._~:-]) o+=$c ;; *) o+=$(printf '%%%02X' "'$c") ;; esac
  done
  printf '\e]7;file://%s%s\a' "$HOST" "$o"
}
autoload -Uz add-zsh-hook
add-zsh-hook precmd __arvine_osc7
"##;

const FISH: &str = r##"function __arvine_osc7 --on-event fish_prompt
    printf '\e]7;file://%s%s\a' (hostname 2>/dev/null) (string escape --style=url -- $PWD)
end
"##;

const POWERSHELL: &str = r##"if (-not $global:__arvine_prompt) { $global:__arvine_prompt = $function:prompt }
function global:prompt {
    if ($PWD.Provider.Name -eq 'FileSystem') {
        $p = [System.Uri]::EscapeDataString($PWD.ProviderPath.Replace('\', '/')) -replace '%2F', '/' -replace '%3A', ':'
        if ($p -match '^[A-Za-z]:') { $p = "/$p" }
        [Console]::Write("$([char]27)]7;file://$p$([char]7)")
    }
    & $global:__arvine_prompt
}
"##;

pub fn snippet(shell: &str) -> Result<&'static str, String> {
    match shell {
        "bash" => Ok(BASH),
        "zsh" => Ok(ZSH),
        "fish" => Ok(FISH),
        "powershell" => Ok(POWERSHELL),
        other => Err(format!(
            "unsupported shell '{other}'; supported: {}",
            SHELLS.join(", ")
        )),
    }
}
