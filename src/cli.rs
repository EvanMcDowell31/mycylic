//! The `mycylic` command line: flags parsed by hand, one function per command.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;

use crate::graph::Version;
use crate::key::TestnetKey;
use crate::network::{BASE_SEPOLIA, Network};
use crate::store::Store;
use crate::{Context, Error, Result, bail};

pub const USAGE: &str = "\
mycylic: graphs you make, traverse and see, with every version on a blockchain

usage:
  mycylic token <chain> <address> [--transfers N] [--holders N] [--name REF]
      Graph a token's holders and transfers (chain: eth or base) and save a version.
  mycylic log [<ref>]
      List versions, newest first, with where each went on-chain.
  mycylic view [<ref>] [--out FILE.html] [--port N]
      Serve the viewer on 127.0.0.1, or write it to one self-contained page.
  mycylic publish <ref> [--network base-sepolia] [--hash-only] [--again]
      Put a version on the test network: the whole graph, or only its hash.
  mycylic fetch <tx-hash> [--network base-sepolia] [--name REF]
      Rebuild a version from chain data alone and check its hash.
  mycylic verify [<ref>]
      Check that a version's recorded transactions carry its hash.
  mycylic address
      Print the testnet address, making its key on first use.

A <ref> is a ref name, a version hash, or the start of one (0x and six or more hex digits).
For tests and other endpoints: --api URL (token), --rpc URL (token on base, publish, fetch, verify).
";

/// Where a run reads and writes: the working directory (for `.mycylic/`) and the key's folder.
pub struct Env {
    pub cwd: PathBuf,
    pub config_dir: PathBuf,
}

impl Env {
    /// Reads the process environment once: `MYCYLIC_CONFIG_DIR`, else `~/.config/mycylic`.
    pub fn from_process() -> Result<Env> {
        let cwd = std::env::current_dir().context(|| "finding the working directory")?;
        let config_dir = match std::env::var_os("MYCYLIC_CONFIG_DIR") {
            Some(d) => PathBuf::from(d),
            None => match std::env::var_os("HOME") {
                Some(h) => PathBuf::from(h).join(".config").join("mycylic"),
                None => bail!(
                    "HOME is not set, so there is no ~/.config/mycylic; set MYCYLIC_CONFIG_DIR"
                ),
            },
        };
        Ok(Env { cwd, config_dir })
    }

    pub fn store(&self) -> Store {
        Store::at(&self.cwd)
    }
}

pub fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let fail = |e: Error| {
        eprintln!("mycylic: {e}");
        ExitCode::FAILURE
    };
    let env = match Env::from_process() {
        Ok(e) => e,
        Err(e) => return fail(e),
    };
    let rt = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => return fail(Error::new(format!("starting the runtime: {e}"))),
    };
    let mut out = std::io::stdout();
    match rt.block_on(run(&args, &env, &mut out)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => fail(e),
    }
}

/// Runs one command. Results go to `out`; progress goes to stderr.
pub async fn run(args: &[String], env: &Env, out: &mut dyn Write) -> Result<()> {
    let Some((cmd, rest)) = args.split_first() else {
        out.write_all(USAGE.as_bytes())?;
        return Ok(());
    };
    match cmd.as_str() {
        "log" => log(rest, env, out),
        "address" => address(rest, env, out),
        "help" | "-h" | "--help" => Ok(out.write_all(USAGE.as_bytes())?),
        "version" | "-V" | "--version" => {
            Ok(writeln!(out, "mycylic {}", env!("CARGO_PKG_VERSION"))?)
        }
        other => bail!("unknown command {other:?}\n\n{USAGE}"),
    }
}

// ---------- flags ----------

#[derive(Default)]
pub(crate) struct Flags {
    pub pos: Vec<String>,
    pub vals: BTreeMap<&'static str, String>,
    pub on: BTreeSet<&'static str>,
}

impl Flags {
    /// Reads `--name value`, `--name=value` and bare switches; anything else is positional.
    pub fn parse(
        args: &[String],
        values: &[&'static str],
        switches: &[&'static str],
    ) -> Result<Flags> {
        let mut f = Flags::default();
        let mut i = 0;
        while i < args.len() {
            let a = &args[i];
            if let Some(flag) = a.strip_prefix("--") {
                let (name, inline) = match flag.split_once('=') {
                    Some((n, v)) => (n, Some(v.to_string())),
                    None => (flag, None),
                };
                if let Some(&k) = values.iter().find(|&&k| k == name) {
                    let v = match inline {
                        Some(v) => v,
                        None => {
                            i += 1;
                            args.get(i)
                                .cloned()
                                .context(|| format!("--{name} needs a value"))?
                        }
                    };
                    f.vals.insert(k, v);
                } else if let Some(&k) = switches.iter().find(|&&k| k == name) {
                    if inline.is_some() {
                        bail!("--{name} takes no value");
                    }
                    f.on.insert(k);
                } else {
                    bail!("unknown option --{name}\n\n{USAGE}");
                }
            } else {
                f.pos.push(a.clone());
            }
            i += 1;
        }
        Ok(f)
    }

    /// At most `n` positional arguments.
    pub fn at_most(&self, n: usize) -> Result<()> {
        if self.pos.len() > n {
            bail!("too many arguments: {}\n\n{USAGE}", self.pos[n..].join(" "));
        }
        Ok(())
    }
}

// ---------- address ----------

fn address(args: &[String], env: &Env, out: &mut dyn Write) -> Result<()> {
    let f = Flags::parse(args, &[], &[])?;
    f.at_most(0)?;
    let (key, made) = TestnetKey::load_or_create(&env.config_dir)?;
    if made {
        eprintln!(
            "made a new testnet key in {} (mode 0600); it signs for base-sepolia only",
            TestnetKey::path(&env.config_dir).display()
        );
    }
    let a = key.address();
    writeln!(out, "{a}")?;
    eprintln!("on base-sepolia: {}/address/{a}", BASE_SEPOLIA.explorer);
    Ok(())
}

// ---------- log ----------

/// One line on what a version is a graph of.
pub fn describe(v: &Version) -> String {
    let s = &v.source;
    if s["kind"] == "token" {
        format!(
            "{} on {}, {} holders, {} transfers",
            s["token"]["symbol"].as_str().unwrap_or("?"),
            s["chain"].as_str().unwrap_or("?"),
            s["holders"]["count"],
            s["transfers"]["count"],
        )
    } else {
        "a graph".into()
    }
}

fn log(args: &[String], env: &Env, out: &mut dyn Write) -> Result<()> {
    let f = Flags::parse(args, &[], &[])?;
    f.at_most(1)?;
    let store = env.store();
    let (hash, name) = store.resolve(f.pos.first().map(String::as_str))?;
    let history = store.history(&hash)?;
    for (i, (h, v)) in history.iter().enumerate() {
        let tag = match (&name, i) {
            (Some(n), 0) => format!(" ({n})"),
            _ => String::new(),
        };
        writeln!(out, "version {h}{tag}")?;
        writeln!(
            out,
            "  {} · {} nodes · {} edges · {}",
            v.created,
            v.nodes.len(),
            v.edges.len(),
            describe(v)
        )?;
        writeln!(out, "  parent {}", v.parent.as_deref().unwrap_or("none"))?;
        for a in store.anchors(h)? {
            let link = match Network::by_name(&a.network) {
                Ok(n) => n.tx_url(a.head()),
                Err(_) => a.head().to_string(),
            };
            let block = a.block.map(|b| format!(", block {b}")).unwrap_or_default();
            writeln!(out, "  on-chain {} ({}{block}): {link}", a.network, a.mode)?;
        }
        writeln!(out)?;
    }
    if let Some((_, oldest)) = history.last()
        && let Some(p) = &oldest.parent
    {
        writeln!(out, "(the parent {p} is not in this store)")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(s: &str) -> Vec<String> {
        s.split_whitespace().map(String::from).collect()
    }

    #[test]
    fn flags_and_positionals() {
        let f = Flags::parse(
            &args("eth 0xab --holders 20 --name=uni --hash-only"),
            &["holders", "name"],
            &["hash-only"],
        )
        .unwrap();
        assert_eq!(f.pos, ["eth", "0xab"]);
        assert_eq!(f.vals.get("holders").map(String::as_str), Some("20"));
        assert_eq!(f.vals.get("name").map(String::as_str), Some("uni"));
        assert!(f.on.contains("hash-only"));
        assert!(Flags::parse(&args("--nope"), &[], &[]).is_err());
        assert!(Flags::parse(&args("--name"), &["name"], &[]).is_err());
        assert!(Flags::parse(&args("--hash-only=1"), &[], &["hash-only"]).is_err());
        assert!(f.at_most(2).is_ok() && f.at_most(1).is_err());
    }
}
