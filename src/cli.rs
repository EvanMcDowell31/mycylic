//! The `mycylic` command line: flags parsed by hand, one function per command.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{ExitCode, Stdio};

use std::time::Duration;

use crate::baserpc;
use crate::blockscout::{self, Blockscout};
use crate::canon;
use crate::chain;
use crate::eth::{self, Address};
use crate::graph::{self, Version};
use crate::jgf;
use crate::key::TestnetKey;
use crate::network::{BASE_SEPOLIA, Network};
use crate::rpc::Rpc;
use crate::store::{self, Anchor, Store};
use crate::view as viewer;
use crate::zen::{self, Since};
use crate::{Context, Error, Result, bail, time};

pub const USAGE: &str = "\
mycylic: graphs you make, traverse and see, with every version on a blockchain

usage:
  mycylic token <chain> <address> [--transfers N] [--holders N] [--name REF]
      Graph a token's holders and transfers (chain: eth or base) and save a version.
  mycylic import irie-zen [- | FILE] [--name REF] [--keep-head]
      Graph Irie's zen from `irie ctl zen export` (or an export on stdin, or in a file), checking
      every version's SHA-512 and parent. It stays on this Mac: a zen is private.
  mycylic import jgf <FILE | -> [--title TEXT] [--name REF] [--keep-head]
      Graph a JSON Graph Format file (version 2), keeping every node's label and metadata and every
      edge's relation, label and metadata. The ref defaults to the title in lower case. Import a
      changed file again and the same graph gets a new version, kept as only what changed. It
      stays on this Mac: an imported graph is private.
  mycylic log [<ref>]
      List versions, newest first, with what each changed and where each went on-chain.
  mycylic view [<ref>] [--out FILE.html [--public]] [--port N]
      Serve the viewer on 127.0.0.1, or write it to one self-contained page. --public makes
      that page for the web: no ref, nothing about being private, and a link to Mycylic.
  mycylic publish <ref> [--network base-sepolia] [--hash-only] [--again]
      Put a version on the test network: the whole graph, or only its hash.
  mycylic anchor <sha512:HEX> [--network base-sepolia] [--again]
      Put another tool's SHA-512 name, such as zen's newest version, on the test network: that
      hash and nothing else.
  mycylic fetch <tx-hash> [--network base-sepolia] [--name REF]
      Rebuild a version from chain data alone and check its hash.
  mycylic verify [<ref> | <sha512:HEX>]
      Check that a version's (or an anchored hash's) recorded transactions carry it.
  mycylic address
      Print the testnet address, making its key on first use.

A <ref> is a ref name, a version hash, or the start of one (0x and six or more hex digits).
--keep-head leaves HEAD where it is, for an import another tool runs to keep a graph in step.
For tests and other endpoints: --api URL (token), --rpc URL (token on base, publish, anchor,
fetch, verify).
";

/// Where a run reads and writes: the working directory (for `.mycylic/`) and the key's folder,
/// and the Irie command that `import irie-zen` runs.
pub struct Env {
    pub cwd: PathBuf,
    pub config_dir: PathBuf,
    pub irie: Option<PathBuf>,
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
        Ok(Env {
            cwd,
            config_dir,
            irie: find_irie(),
        })
    }

    pub fn store(&self) -> Store {
        Store::at(&self.cwd)
    }
}

/// Irie's command: `IRIE_BIN` (set in Irie's own sessions), else `irie` on the PATH, else where
/// Irie installs itself, `~/.local/share/irie/bin/irie`.
fn find_irie() -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let runnable = |p: &Path| {
        p.metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    };
    if let Some(bin) = std::env::var_os("IRIE_BIN").filter(|b| !b.is_empty()) {
        return Some(PathBuf::from(bin));
    }
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            let p = dir.join("irie");
            if runnable(&p) {
                return Some(p);
            }
        }
    }
    let home = PathBuf::from(std::env::var_os("HOME")?);
    let p = home.join(".local/share/irie/bin/irie");
    runnable(&p).then_some(p)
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
        "token" => token(rest, env, out).await,
        "import" => import(rest, env, out).await,
        "log" => log(rest, env, out),
        "view" => view(rest, env, out).await,
        "address" => address(rest, env, out),
        "publish" => publish(rest, env, out).await,
        "anchor" => anchor(rest, env, out).await,
        "fetch" => fetch(rest, env, out).await,
        "verify" => verify(rest, env, out).await,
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

    pub fn val(&self, name: &str) -> Option<&str> {
        self.vals.get(name).map(String::as_str)
    }

    pub fn on(&self, name: &str) -> bool {
        self.on.contains(name)
    }

    /// A whole number in `lo..=hi`, or the default.
    pub fn count(&self, name: &str, default: u64, lo: u64, hi: u64) -> Result<u64> {
        let Some(v) = self.val(name) else {
            return Ok(default);
        };
        match v.parse::<u64>() {
            Ok(n) if (lo..=hi).contains(&n) => Ok(n),
            _ => bail!("--{name} takes a whole number from {lo} to {hi}, not {v:?}"),
        }
    }

    /// At most `n` positional arguments.
    pub fn at_most(&self, n: usize) -> Result<()> {
        if self.pos.len() > n {
            bail!("too many arguments: {}\n\n{USAGE}", self.pos[n..].join(" "));
        }
        Ok(())
    }
}

// ---------- token ----------

async fn token(args: &[String], env: &Env, out: &mut dyn Write) -> Result<()> {
    let f = Flags::parse(args, &["transfers", "holders", "name", "api", "rpc"], &[])?;
    let [chain, address] = f.pos.as_slice() else {
        bail!("token takes a chain (eth or base) and a token address\n\n{USAGE}");
    };
    let chain = graph::Chain::parse(chain)?;
    let address = Address::parse(address)?;
    let transfers = f.count("transfers", 500, 1, 10_000)? as usize;
    let holders = f.count("holders", 50, 0, 1_000)? as usize;
    if let Some(name) = f.val("name") {
        store::check_ref_name(name)?;
    }
    let data = match chain {
        graph::Chain::Eth => {
            if f.val("rpc").is_some() {
                bail!("--rpc is for base; Ethereum data comes from Blockscout (--api)");
            }
            let api = Blockscout::new(f.val("api").unwrap_or(blockscout::ETH))?;
            api.fetch(chain, address, holders, transfers).await?
        }
        graph::Chain::Base => {
            if f.val("api").is_some() {
                bail!("--api is for eth; Base data comes from its RPC (--rpc)");
            }
            let gap = Duration::from_millis(250);
            let rpc = match f.val("rpc") {
                Some(url) => Rpc::new(url, gap)?,
                None => Rpc::with_fallbacks(baserpc::BASE_RPCS, gap, baserpc::BASE_CHAIN_ID)?,
            };
            baserpc::fetch(&rpc, address, holders, transfers).await?
        }
    };
    let store = env.store();
    let name = match f.val("name") {
        Some(n) => n.to_string(),
        None => store::default_ref(chain.prefix(), &data.token.symbol, &address.lower()),
    };
    let _lock = store.lock()?;
    let parent = store.get_ref(&name)?;
    let v = graph::token_graph(&data, parent.clone(), time::now_rfc3339())?;
    let hash = store.put(&v)?;
    store.set_ref(&name, &hash)?;
    store.set_head(&name)?;
    writeln!(
        out,
        "{} · {} nodes · {} edges",
        describe(&v.source),
        v.nodes.len(),
        v.edges.len()
    )?;
    let after = parent
        .map(|p| format!(", after {}", &p[..10]))
        .unwrap_or_default();
    writeln!(out, "version {hash} ({name}{after})")?;
    writeln!(out, "  see it: mycylic view {name}")?;
    writeln!(out, "  put it on-chain: mycylic publish {name}")?;
    Ok(())
}

// ---------- import ----------

/// How long Irie may take to answer.
const IRIE_WAIT: Duration = Duration::from_secs(60);

async fn import(args: &[String], env: &Env, out: &mut dyn Write) -> Result<()> {
    let f = Flags::parse(args, &["name", "title"], &["keep-head"])?;
    f.at_most(2)?;
    match f.pos.first().map(String::as_str) {
        Some("irie-zen") => import_zen(&f, env, out).await,
        Some(jgf::KIND) => import_jgf(&f, env, out),
        Some(other) => bail!(
            "Mycylic imports irie-zen (Irie's zen) and jgf (a JSON Graph file), not {other:?}"
        ),
        None => bail!("import needs to know what to import: irie-zen or jgf\n\n{USAGE}"),
    }
}

/// What a file holds, or stdin for `-`: at most `max` bytes and one more, so a reader can tell the
/// input was too big.
fn read_input(from: &str, env: &Env, what: &str, max: usize) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    if from == "-" {
        let mut stdin = std::io::stdin();
        if stdin.is_terminal() {
            eprintln!("reading {what} from stdin (Ctrl-D ends it)");
        }
        (&mut stdin)
            .take(max as u64 + 1)
            .read_to_end(&mut bytes)
            .context(|| format!("reading {what} from stdin"))?;
        return Ok(bytes);
    }
    let path = env.cwd.join(from);
    std::fs::File::open(&path)
        .and_then(|f| f.take(max as u64 + 1).read_to_end(&mut bytes))
        .context(|| format!("reading {}", path.display()))?;
    Ok(bytes)
}

async fn import_zen(f: &Flags, env: &Env, out: &mut dyn Write) -> Result<()> {
    if f.val("title").is_some() {
        bail!("--title names a JSON Graph import; a zen's graph needs none");
    }
    let name = f.val("name").unwrap_or(zen::REF);
    store::check_ref_name(name)?;
    let history = match f.pos.get(1).map(String::as_str) {
        None => {
            let irie = env.irie.as_deref().context(|| {
                "can't find Irie: set IRIE_BIN, or pipe its export in: \
                 irie ctl zen export | mycylic import irie-zen -"
            })?;
            // The newest version first, so an export taken after it must hold it.
            let head = run_irie(irie, &["ctl", "zen", "log", "-n", "1", "--json"]).await?;
            let export = run_irie(irie, &["ctl", "zen", "export"]).await?;
            let history = zen::read_export(&export)?;
            zen::check_head(&history, &head)?;
            history
        }
        Some(from) => zen::read_export(&read_input(from, env, "an export", zen::MAX_BYTES)?)?,
    };
    let newest = &history[history.len() - 1].name;
    let store = env.store();
    let _lock = store.lock()?;
    let parent = store.get_ref(name)?;
    if let Some(p) = &parent {
        let old = store.get(p)?;
        let since = zen::since(&old, &history).context(|| {
            format!(
                "{name} holds {}; import with another --name",
                describe(&old.source)
            )
        })?;
        match since {
            Since::Same => {
                if !f.on("keep-head") {
                    store.set_head(name)?;
                }
                writeln!(
                    out,
                    "{name} already holds zen up to {newest}: nothing changed"
                )?;
                return import_hints(out, name, newest);
            }
            Since::Older => bail!(
                "this export ends at {newest}, and {name} already holds versions after it: \
                 nothing changed"
            ),
            Since::Newer => {}
            Since::Apart => eprintln!(
                "note: this zen doesn't hold {}, the newest version {name} had: its history \
                 started over, so the new graph follows the old one",
                old.source["head"].as_str().unwrap_or("?")
            ),
        }
    }
    let v = zen::graph(&history, parent.clone())?;
    let hash = store.put(&v)?;
    store.set_ref(name, &hash)?;
    if !f.on("keep-head") {
        store.set_head(name)?;
    }
    writeln!(
        out,
        "{} · {} nodes · {} edges",
        describe(&v.source),
        v.nodes.len(),
        v.edges.len()
    )?;
    let after = parent
        .map(|p| format!(", after {}", &p[..10]))
        .unwrap_or_default();
    writeln!(out, "version {hash} ({name}{after})")?;
    import_hints(out, name, newest)
}

/// Graphs a JSON Graph file under its title (or `--title`), in the ref the title names (or
/// `--name`). The same file again changes nothing; a changed one follows the ref's last version,
/// kept as only what changed. A file is read once the store is locked, so imports of one file run
/// one after another never go back to an older copy of it.
fn import_jgf(f: &Flags, env: &Env, out: &mut dyn Write) -> Result<()> {
    let from = f
        .pos
        .get(1)
        .context(|| format!("import jgf needs a file, or - to read one from stdin\n\n{USAGE}"))?;
    if let Some(n) = f.val("name") {
        store::check_ref_name(n)?;
    }
    let read = || read_input(from, env, "a JSON Graph", jgf::MAX_BYTES);
    let piped = if from == "-" { Some(read()?) } else { None };
    let store = env.store();
    let _lock = store.lock()?;
    let file = jgf::read(&match piped {
        Some(bytes) => bytes,
        None => read()?,
    })?;
    let title = match f.val("title") {
        Some(t) => jgf::check_title(t)?,
        None => file.title(),
    };
    let name = match f.val("name") {
        Some(n) => n.to_string(),
        None => jgf::ref_for(&title),
    };
    store::check_ref_name(&name)?;
    let parent = store.get_ref(&name)?;
    let v = jgf::graph(&file, &title, parent.clone(), time::now_rfc3339())?;
    if let Some(p) = &parent {
        let old = store.get(p)?;
        if old.source["kind"] != jgf::KIND {
            bail!(
                "{name} holds {}; import with another --name",
                describe(&old.source)
            );
        }
        if jgf::same(&old, &v)? {
            if !f.on("keep-head") {
                store.set_head(&name)?;
            }
            writeln!(out, "{name} already holds this graph: nothing changed")?;
            return jgf_hints(out, &name);
        }
    }
    let hash = store.put(&v)?;
    // What it changed, as the store kept it: the parent read above is still at hand.
    let changed = if parent.is_some() {
        store.history(&hash, 1)?.pop().and_then(|s| s.changes)
    } else {
        None
    };
    store.set_ref(&name, &hash)?;
    if !f.on("keep-head") {
        store.set_head(&name)?;
    }
    writeln!(
        out,
        "{} · {} nodes · {} edges",
        describe(&v.source),
        v.nodes.len(),
        v.edges.len()
    )?;
    let after = parent
        .map(|p| format!(", after {}", &p[..10]))
        .unwrap_or_default();
    writeln!(out, "version {hash} ({name}{after})")?;
    if let Some(c) = changed {
        writeln!(out, "  what changed: {c}")?;
    }
    jgf_hints(out, &name)
}

fn jgf_hints(out: &mut dyn Write, name: &str) -> Result<()> {
    writeln!(out, "  see it: mycylic view {name}")?;
    writeln!(
        out,
        "  it stays on this Mac: an imported graph is private, so only its hash may go on-chain"
    )?;
    Ok(())
}

fn import_hints(out: &mut dyn Write, name: &str, newest: &str) -> Result<()> {
    writeln!(out, "  see it: mycylic view {name}")?;
    writeln!(
        out,
        "  put zen's newest version on-chain, its hash only: mycylic anchor {newest}"
    )?;
    Ok(())
}

/// Runs one of Irie's commands and returns what it printed.
async fn run_irie(irie: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let shown = format!("irie {}", args.join(" "));
    let run = tokio::process::Command::new(irie)
        .args(args)
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output();
    let o = tokio::time::timeout(IRIE_WAIT, run)
        .await
        .map_err(|_| {
            Error::new(format!(
                "`{shown}` gave no answer in {} s",
                IRIE_WAIT.as_secs()
            ))
        })?
        .context(|| format!("running `{shown}` ({})", irie.display()))?;
    if !o.status.success() {
        let said = String::from_utf8_lossy(&o.stderr);
        bail!("`{shown}` failed ({}): {}", o.status, said.trim());
    }
    Ok(o.stdout)
}

// ---------- view ----------

/// The viewer's port unless --port says otherwise: MYCY on a phone's keypad.
pub const VIEW_PORT: u16 = 6929;

async fn view(args: &[String], env: &Env, out: &mut dyn Write) -> Result<()> {
    let f = Flags::parse(args, &["out", "port"], &["public"])?;
    f.at_most(1)?;
    if f.on("public") && f.val("out").is_none() {
        bail!(
            "--public is for a page written with --out, to put on the web; the viewer itself serves this Mac only"
        );
    }
    let store = env.store();
    let spec = f.pos.first().cloned();
    let (hash, name) = store.resolve(spec.as_deref())?;
    let name = name.or_else(|| match spec {
        None => store.head().ok().flatten(),
        Some(_) => None,
    });
    if let Some(path) = f.val("out") {
        let public = f.on("public");
        let html = viewer::page(&store, &hash, name.as_deref(), false, public)?;
        let path = env.cwd.join(path);
        store::write_atomic(&path, html.as_bytes())?;
        writeln!(
            out,
            "wrote {} ({} kB), a page that needs nothing else{}",
            path.display(),
            html.len() / 1024,
            if public { ", for the web" } else { "" }
        )?;
        return Ok(());
    }
    let port = u16::try_from(f.count("port", VIEW_PORT.into(), 0, 65_535)?).unwrap_or(VIEW_PORT);
    let listener = viewer::bind(port).await?;
    let addr = listener.local_addr()?;
    writeln!(
        out,
        "viewing {} at http://{addr}/ (on this Mac only; Ctrl-C stops it)",
        name.as_deref().unwrap_or(&hash)
    )?;
    out.flush()?;
    viewer::serve(listener, viewer::router(env.cwd.clone(), spec)).await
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

// ---------- publish, fetch, verify ----------

/// A client for the network's own public endpoint, or for `--rpc`.
fn rpc_for(url: Option<&str>, net: &Network) -> Result<Rpc> {
    Rpc::new(url.unwrap_or(net.rpc), Duration::from_millis(250))
}

async fn publish(args: &[String], env: &Env, out: &mut dyn Write) -> Result<()> {
    let f = Flags::parse(args, &["network", "rpc"], &["hash-only", "again"])?;
    f.at_most(1)?;
    let store = env.store();
    let (hash, _) = store.resolve(f.pos.first().map(String::as_str))?;
    let net = Network::by_name(f.val("network").unwrap_or(BASE_SEPOLIA.name))?;
    let hash_only = f.on("hash-only");
    let mode = if hash_only { "hash-only" } else { "full" };
    let v = store.get(&hash)?;
    if v.source["private"] == true && !hash_only {
        bail!(
            "{hash} is private ({}): Mycylic puts a private graph on-chain only as its hash. \
             `mycylic publish --hash-only` does that",
            describe(&v.source)
        );
    }
    if !f.on("again")
        && let Some(a) = store
            .anchors(&hash)?
            .into_iter()
            .find(|a| a.network == net.name && a.mode == mode)
    {
        writeln!(
            out,
            "{hash} is already on {} ({mode}): {}",
            net.name,
            net.tx_url(a.head())
        )?;
        writeln!(out, "  (--again sends it once more)")?;
        return Ok(());
    }
    let key = TestnetKey::load(&env.config_dir)?;
    let bytes = store.bytes(&hash)?;
    let rpc = rpc_for(f.val("rpc"), net)?;
    eprintln!(
        "publishing {hash} to {} ({mode}, {} bytes) from {}",
        net.name,
        bytes.len(),
        key.address()
    );
    let job = chain::Job {
        hash: &hash,
        canonical: &bytes,
        parent: v.parent.as_deref(),
        hash_only,
    };
    let a = chain::publish(&rpc, net, &key, job).await?;
    store.add_anchor(&hash, a.clone())?;
    let n = a.txs.len();
    writeln!(
        out,
        "on-chain: {hash} on {} ({mode}, {n} transaction{})",
        net.name,
        if n == 1 { "" } else { "s" }
    )?;
    writeln!(out, "  {}", net.tx_url(a.head()))?;
    writeln!(
        out,
        "  rebuild it from the chain alone: mycylic fetch {}",
        a.head()
    )?;
    Ok(())
}

/// Reads a `sha512:` name, in either case, as Irie writes them.
fn outside_name(given: &str) -> Result<String> {
    let name = given.to_ascii_lowercase();
    if canon::is_digest(&name) {
        return Ok(name);
    }
    if graph::is_hash(&name) {
        bail!(
            "{given} is a Mycylic version's name: `mycylic publish --hash-only` puts that \
             on-chain, with its parent"
        );
    }
    bail!(
        "{given:?} is not a SHA-512 name: anchor takes sha512: and 128 hex digits, as \
         `irie ctl zen log --json` and `mycylic import irie-zen` print them"
    )
}

async fn anchor(args: &[String], env: &Env, out: &mut dyn Write) -> Result<()> {
    let f = Flags::parse(args, &["network", "rpc"], &["again"])?;
    f.at_most(1)?;
    let given = f
        .pos
        .first()
        .context(|| format!("anchor needs a sha512: name\n\n{USAGE}"))?;
    let name = outside_name(given)?;
    let net = Network::by_name(f.val("network").unwrap_or(BASE_SEPOLIA.name))?;
    let store = env.store();
    if !f.on("again")
        && let Some(a) = store
            .outside_anchors(&name)?
            .into_iter()
            .find(|a| a.network == net.name)
    {
        writeln!(
            out,
            "{name} is already on {}: {}",
            net.name,
            net.tx_url(a.head())
        )?;
        writeln!(out, "  (--again sends it once more)")?;
        return Ok(());
    }
    let key = TestnetKey::load(&env.config_dir)?;
    let rpc = rpc_for(f.val("rpc"), net)?;
    eprintln!(
        "anchoring {name} on {} from {}: the hash, and nothing else",
        net.name,
        key.address()
    );
    let hash = eth::hash64(&format!("0x{}", &name[7..]))?;
    let a = chain::anchor_outside(&rpc, net, &key, hash).await?;
    store.add_outside_anchor(&name, a.clone())?;
    writeln!(out, "on-chain: {name} on {} (its hash only)", net.name)?;
    writeln!(out, "  {}", net.tx_url(a.head()))?;
    writeln!(out, "  check it: mycylic verify {name}")?;
    Ok(())
}

async fn fetch(args: &[String], env: &Env, out: &mut dyn Write) -> Result<()> {
    let f = Flags::parse(args, &["network", "rpc", "name"], &[])?;
    f.at_most(1)?;
    let tx = f
        .pos
        .first()
        .context(|| format!("fetch needs a transaction hash\n\n{USAGE}"))?;
    let net = Network::by_name(f.val("network").unwrap_or(BASE_SEPOLIA.name))?;
    let rpc = rpc_for(f.val("rpc"), net)?;
    let r = chain::fetch(&rpc, net, tx).await?;
    let store = env.store();
    if r.outside {
        let block = r
            .block
            .map(|b| format!(" in block {b}"))
            .unwrap_or_default();
        writeln!(
            out,
            "{tx} anchors an outside hash, and nothing else: {}",
            r.hash
        )?;
        writeln!(out, "  sent by {}{block}", r.from.checksum())?;
        let recorded = store
            .outside_anchors(&r.hash)?
            .iter()
            .any(|a| a.txs == r.txs);
        writeln!(
            out,
            "  {}",
            if recorded {
                "this store recorded that anchor when it sent it"
            } else {
                "Mycylic keeps nothing for it: the hash is for the tool that made it to match"
            }
        )?;
        return Ok(());
    }
    let anchor = Anchor {
        network: net.name.into(),
        chain_id: net.chain_id,
        mode: if r.hash_only { "hash-only" } else { "full" }.into(),
        txs: r.txs.clone(),
        from: r.from.checksum(),
        block: r.block,
        recorded: time::now_rfc3339(),
    };
    let Some(bytes) = &r.bytes else {
        writeln!(out, "{tx} anchors version {} by its hash only", r.hash)?;
        writeln!(out, "  parent {}", r.parent.as_deref().unwrap_or("none"))?;
        if store.has(&r.hash) {
            store.add_anchor(&r.hash, anchor)?;
            writeln!(
                out,
                "  this store holds that version, so its hash is confirmed"
            )?;
        } else {
            writeln!(
                out,
                "  the graph itself is not on-chain, and this store doesn't hold it"
            )?;
        }
        return Ok(());
    };
    let v = Version::from_canonical(bytes)?;
    let hash = store.put(&v)?;
    if hash != r.hash {
        bail!("stored as {hash}, not {}", r.hash);
    }
    store.add_anchor(&hash, anchor)?;
    if let Some(name) = f.val("name") {
        store.set_ref(name, &hash)?;
    }
    let n = r.txs.len();
    writeln!(
        out,
        "rebuilt {hash} from {n} transaction{} on {}: the hash matches",
        if n == 1 { "" } else { "s" },
        net.name
    )?;
    writeln!(
        out,
        "  {} · {} nodes · {} edges · {}",
        v.created,
        v.nodes.len(),
        v.edges.len(),
        describe(&v.source)
    )?;
    Ok(())
}

async fn verify(args: &[String], env: &Env, out: &mut dyn Write) -> Result<()> {
    let f = Flags::parse(args, &["rpc"], &[])?;
    f.at_most(1)?;
    let store = env.store();
    if let Some(given) = f.pos.first()
        && given.to_ascii_lowercase().starts_with("sha512:")
    {
        let name = outside_name(given)?;
        let anchors = store.outside_anchors(&name)?;
        if anchors.is_empty() {
            bail!("{name} was never anchored from here: `mycylic anchor {name}` does that");
        }
        for a in &anchors {
            let net = Network::by_name(&a.network)?;
            let rpc = rpc_for(f.val("rpc"), net)?;
            chain::verify_outside(&rpc, net, &name, a).await?;
            writeln!(
                out,
                "ok: {} carries {name} (its hash only)",
                net.tx_url(a.head())
            )?;
        }
        return Ok(());
    }
    let (hash, _) = store.resolve(f.pos.first().map(String::as_str))?;
    let anchors = store.anchors(&hash)?;
    if anchors.is_empty() {
        bail!("{hash} is not on-chain yet: `mycylic publish` puts it there");
    }
    let local = store.bytes(&hash)?;
    for a in &anchors {
        let net = Network::by_name(&a.network)?;
        let rpc = rpc_for(f.val("rpc"), net)?;
        chain::verify(&rpc, net, &hash, &local, a).await?;
        writeln!(
            out,
            "ok: {} carries {hash} ({})",
            net.tx_url(a.head()),
            a.mode
        )?;
    }
    Ok(())
}

// ---------- log ----------

/// One line on what a version is a graph of, from its source.
pub fn describe(s: &serde_json::Value) -> String {
    if s["kind"] == "token" {
        format!(
            "{} on {}, {} holders, {} transfers",
            s["token"]["symbol"].as_str().unwrap_or("?"),
            s["chain"].as_str().unwrap_or("?"),
            s["holders"]["count"],
            s["transfers"]["count"],
        )
    } else if s["kind"] == zen::KIND {
        format!(
            "Irie's zen, {} versions, {} states",
            s["versions"], s["states"]
        )
    } else if s["kind"] == jgf::KIND {
        format!("{}, a JSON Graph file", s["title"].as_str().unwrap_or("?"))
    } else {
        "a graph".into()
    }
}

fn log(args: &[String], env: &Env, out: &mut dyn Write) -> Result<()> {
    let f = Flags::parse(args, &[], &[])?;
    f.at_most(1)?;
    let store = env.store();
    let (hash, name) = store.resolve(f.pos.first().map(String::as_str))?;
    let history = store.history(&hash, usize::MAX)?;
    for (i, s) in history.iter().enumerate() {
        let tag = match (&name, i) {
            (Some(n), 0) => format!(" ({n})"),
            _ => String::new(),
        };
        writeln!(out, "version {}{tag}", s.hash)?;
        writeln!(
            out,
            "  {} · {} nodes · {} edges · {}",
            s.created,
            s.nodes,
            s.edges,
            describe(&s.source)
        )?;
        writeln!(out, "  parent {}", s.parent.as_deref().unwrap_or("none"))?;
        if let Some(c) = &s.changes {
            writeln!(out, "  what changed: {c}")?;
        }
        for a in store.anchors(&s.hash)? {
            let link = match Network::by_name(&a.network) {
                Ok(n) => n.tx_url(a.head()),
                Err(_) => a.head().to_string(),
            };
            let block = a.block.map(|b| format!(", block {b}")).unwrap_or_default();
            writeln!(out, "  on-chain {} ({}{block}): {link}", a.network, a.mode)?;
        }
        writeln!(out)?;
    }
    if let Some(oldest) = history.last()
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
