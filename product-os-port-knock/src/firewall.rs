//! Platform firewall adapters.

use crate::{
    config::transport_name, Config, EffectiveLease, Error, Result, ServiceConfig, Transport,
};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    io::Write,
    net::IpAddr,
    process::{Command, Output, Stdio},
    str::FromStr,
    time::Duration,
};

const NFT_TABLE: &str = "product_os_port_knock";
const NFT_MARKER: &str = "product-os-port-knock:v1";
const PF_ANCHOR: &str = "com.product-os/port-knock";
const PF_MARKER: &str = "# product-os-port-knock:v1";
const PF_RULE_LABEL: &str = "product-os-port-knock:v1";

/// OS firewall operations needed by the service.
pub trait FirewallAdapter: Send + Sync {
    /// Install the owned guard rules for configured services.
    fn install_policy(&self, config: &Config) -> Result<()>;
    /// Install or extend one authorized source/service lease.
    fn grant(
        &self,
        service: &ServiceConfig,
        source: IpAddr,
        expires_at: u64,
        now: u64,
    ) -> Result<()>;
    /// Remove all access for one source/service pair.
    fn revoke(&self, service: &ServiceConfig, source: IpAddr) -> Result<()>;
    /// Reconcile the adapter's dynamic state with the durable lease journal.
    fn reconcile(&self, config: &Config, leases: &[EffectiveLease], now: u64) -> Result<()>;
}

/// nftables backend for Linux.
#[derive(Clone, Debug, Default)]
pub struct LinuxNftables {
    /// Executable name, primarily injectable for integration testing.
    pub executable: String,
}

impl LinuxNftables {
    /// Create a backend using `nft` from `PATH`.
    pub fn new() -> Self {
        Self {
            executable: "nft".to_owned(),
        }
    }

    /// Render a replacement ruleset for the owned nftables table.
    pub fn render_policy(config: &Config) -> String {
        let mut script = format!("add table inet {NFT_TABLE} {{ comment \"{NFT_MARKER}\"; }}\n");
        for set in ["tcp4", "tcp6", "udp4", "udp6"] {
            let key_type = if set.ends_with('4') {
                "ipv4_addr"
            } else {
                "ipv6_addr"
            };
            script.push_str(&format!(
                "add set inet {NFT_TABLE} allow_{set} {{ type {key_type} . inet_service; flags timeout; timeout 1d; size 65536; }}\n"
            ));
        }
        script.push_str(&format!(
            "add chain inet {NFT_TABLE} inbound {{ type filter hook input priority -10; policy accept; }}\n"
        ));
        script.push_str(&format!(
            "add rule inet {NFT_TABLE} inbound ip saddr . tcp dport @allow_tcp4 accept\n"
        ));
        script.push_str(&format!(
            "add rule inet {NFT_TABLE} inbound ip6 saddr . tcp dport @allow_tcp6 accept\n"
        ));
        script.push_str(&format!(
            "add rule inet {NFT_TABLE} inbound ip saddr . udp dport @allow_udp4 accept\n"
        ));
        script.push_str(&format!(
            "add rule inet {NFT_TABLE} inbound ip6 saddr . udp dport @allow_udp6 accept\n"
        ));
        render_reject_rule(&mut script, config, Transport::Tcp);
        render_reject_rule(&mut script, config, Transport::Udp);
        script
    }

    /// Render a lease insertion for syntax checks and diagnostics.
    pub fn render_grant(
        service: &ServiceConfig,
        source: IpAddr,
        expires_at: u64,
        now: u64,
    ) -> Result<String> {
        let remaining = expires_at.saturating_sub(now);
        if remaining == 0 {
            return Err(Error::InvalidConfig(
                "cannot install an expired lease".to_owned(),
            ));
        }
        let (set, address) = set_for(service.transport, source);
        Ok(format!(
            "destroy element inet {NFT_TABLE} {set} {{ {address} . {} }}\nadd element inet {NFT_TABLE} {set} {{ {address} . {} timeout {remaining}s }}\n",
            service.port, service.port
        ))
    }

    fn run(&self, args: &[&str], stdin: Option<&str>) -> Result<Output> {
        run_command(&self.executable, args, stdin)
    }

    fn table_exists(&self) -> Result<bool> {
        let output = self.run(&["list", "tables"], None)?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        Ok(stdout
            .lines()
            .any(|line| line.trim() == format!("table inet {NFT_TABLE}")))
    }

    fn ensure_owned_table(&self) -> Result<bool> {
        if !self.table_exists()? {
            return Ok(false);
        }
        let output = self.run(&["list", "table", "inet", NFT_TABLE], None)?;
        if !String::from_utf8_lossy(&output.stdout).contains(NFT_MARKER) {
            return Err(Error::Firewall(format!(
                "refusing to modify existing nftables table inet {NFT_TABLE} without our ownership marker"
            )));
        }
        Ok(true)
    }
}

impl FirewallAdapter for LinuxNftables {
    fn install_policy(&self, config: &Config) -> Result<()> {
        if !cfg!(target_os = "linux") {
            return Err(Error::Unavailable(
                "nftables backend requires Linux".to_owned(),
            ));
        }
        let exists = self.ensure_owned_table()?;
        let mut script = String::new();
        if exists {
            script.push_str(&format!("delete table inet {NFT_TABLE}\n"));
        }
        script.push_str(&Self::render_policy(config));
        let output = self.run(&["-f", "-"], Some(&script))?;
        ensure_success(&self.executable, output)
    }

    fn grant(
        &self,
        service: &ServiceConfig,
        source: IpAddr,
        expires_at: u64,
        now: u64,
    ) -> Result<()> {
        let script = Self::render_grant(service, source, expires_at, now)?;
        let output = self.run(&["-f", "-"], Some(&script))?;
        ensure_success(&self.executable, output)
    }

    fn revoke(&self, service: &ServiceConfig, source: IpAddr) -> Result<()> {
        let (set, address) = set_for(service.transport, source);
        let script = format!(
            "destroy element inet {NFT_TABLE} {set} {{ {address} . {} }}\n",
            service.port
        );
        let output = self.run(&["-f", "-"], Some(&script))?;
        ensure_success(&self.executable, output)
    }

    fn reconcile(&self, config: &Config, leases: &[EffectiveLease], now: u64) -> Result<()> {
        self.install_policy(config)?;
        for lease in leases {
            if let Some(service) = config.service(&lease.service_id) {
                self.grant(service, lease.source_ip, lease.expires_at, now)?;
            }
        }
        Ok(())
    }
}

/// PF backend for administrator-managed macOS hosts.
///
/// PF tables do not carry per-entry lease expiry. The caller must schedule
/// `reconcile` independently of the UDP daemon (for example, through a
/// supervised launchd job) so entries are removed after daemon failure.
#[derive(Clone, Debug, Default)]
pub struct MacPf {
    /// Executable path.
    pub executable: String,
}

impl MacPf {
    /// Create a backend using `/sbin/pfctl`.
    pub fn new() -> Self {
        Self {
            executable: "/sbin/pfctl".to_owned(),
        }
    }

    /// Render PF rules for an administrator-owned anchor.
    pub fn render_policy(config: &Config) -> String {
        let mut rules = format!("{PF_MARKER}\n");
        for service in &config.services {
            let table = pf_table_name(service);
            rules.push_str(&format!("table <{table}> persist\n"));
            match service.transport {
                Transport::Tcp => rules.push_str(&format!(
                    "block return-rst in quick proto tcp from ! <{table}> to any port = {} label \"{PF_RULE_LABEL}\"\n",
                    service.port
                )),
                Transport::Udp => rules.push_str(&format!(
                    "block return-icmp in quick proto udp from ! <{table}> to any port = {} label \"{PF_RULE_LABEL}\"\n",
                    service.port
                )),
            }
        }
        rules
    }

    /// Print a PF anchor reference and generated anchor rules for admin setup.
    pub fn setup_instructions(config: &Config) -> String {
        format!(
            "Add this anchor reference to /etc/pf.conf before broad pass rules:\nanchor \"{PF_ANCHOR}\"\n\nLoad the generated anchor with:\npfctl -a {PF_ANCHOR} -f /path/to/product-os-port-knock.pf\n\nGenerated anchor rules:\n{}",
            Self::render_policy(config)
        )
    }

    /// Validate generated PF rules without loading them.
    pub fn check_policy(&self, config: &Config) -> Result<()> {
        let output = run_command(
            &self.executable,
            &["-n", "-f", "-"],
            Some(&Self::render_policy(config)),
        )?;
        ensure_success(&self.executable, output)
    }

    /// Require the independent launchd lease-expiry job before enabling PF.
    pub fn check_expiry_supervisor(&self) -> Result<()> {
        if !cfg!(target_os = "macos") {
            return Err(Error::Unavailable(
                "launchd expiry supervision requires macOS".to_owned(),
            ));
        }
        let output = run_command(
            "/bin/launchctl",
            &["list", "com.product-os.port-knock-expire"],
            None,
        )?;
        ensure_success("launchctl", output)
            .map_err(|_| Error::Unavailable("load the independent com.product-os.port-knock-expire LaunchDaemon before starting PF enforcement".to_owned()))
    }

    fn run(&self, args: &[&str], stdin: Option<&str>) -> Result<Output> {
        run_command(&self.executable, args, stdin)
    }

    fn ensure_anchor_loaded(&self) -> Result<()> {
        self.ensure_anchor_reference_position()?;
        let output = self.run(&["-a", PF_ANCHOR, "-s", "rules"], None)?;
        ensure_success(&self.executable, output.clone())?;
        if !String::from_utf8_lossy(&output.stdout).contains(PF_RULE_LABEL) {
            return Err(Error::Firewall(format!(
                "PF anchor {PF_ANCHOR} is not loaded with the product-os-port-knock ownership marker; follow the administrator setup instructions"
            )));
        }
        Ok(())
    }

    fn ensure_anchor_reference_position(&self) -> Result<()> {
        let main_rules = self.run(&["-sr"], None)?;
        ensure_success(&self.executable, main_rules.clone())?;
        ensure_pf_anchor_reference_position(&String::from_utf8_lossy(&main_rules.stdout))
    }

    fn update_table(&self, service: &ServiceConfig, source: IpAddr, operation: &str) -> Result<()> {
        let table = pf_table_name(service);
        let address = source.to_string();
        let output = self.run(
            &["-a", PF_ANCHOR, "-t", &table, "-T", operation, &address],
            None,
        )?;
        ensure_success(&self.executable, output)
    }

    fn table_addresses(&self, service: &ServiceConfig) -> Result<HashSet<IpAddr>> {
        let table = pf_table_name(service);
        let output = self.run(&["-a", PF_ANCHOR, "-t", &table, "-T", "show"], None)?;
        ensure_success(&self.executable, output.clone())?;
        Ok(String::from_utf8_lossy(&output.stdout)
            .split_whitespace()
            .filter_map(|field| {
                IpAddr::from_str(
                    field
                        .trim_matches(|ch: char| !ch.is_ascii_hexdigit() && ch != '.' && ch != ':'),
                )
                .ok()
            })
            .collect())
    }
}

impl FirewallAdapter for MacPf {
    fn install_policy(&self, config: &Config) -> Result<()> {
        if !cfg!(target_os = "macos") {
            return Err(Error::Unavailable("PF backend requires macOS".to_owned()));
        }
        self.ensure_anchor_reference_position()?;
        let existing = self.run(&["-a", PF_ANCHOR, "-s", "rules"], None)?;
        ensure_success(&self.executable, existing.clone())?;
        let existing_rules = String::from_utf8_lossy(&existing.stdout);
        ensure_replaceable_anchor_rules(&existing_rules)?;
        let output = self.run(
            &["-a", PF_ANCHOR, "-f", "-"],
            Some(&Self::render_policy(config)),
        )?;
        ensure_success(&self.executable, output)?;
        self.ensure_anchor_loaded()
    }

    fn grant(
        &self,
        service: &ServiceConfig,
        source: IpAddr,
        _expires_at: u64,
        _now: u64,
    ) -> Result<()> {
        self.ensure_anchor_loaded()?;
        if self.table_addresses(service)?.contains(&source) {
            Ok(())
        } else {
            self.update_table(service, source, "add")
        }
    }

    fn revoke(&self, service: &ServiceConfig, source: IpAddr) -> Result<()> {
        self.ensure_anchor_loaded()?;
        self.update_table(service, source, "delete")
    }

    fn reconcile(&self, config: &Config, leases: &[EffectiveLease], now: u64) -> Result<()> {
        if self.ensure_anchor_loaded().is_err() {
            self.install_policy(config)?;
        }
        let mut desired: HashMap<String, Vec<IpAddr>> = HashMap::new();
        for lease in leases.iter().filter(|lease| lease.expires_at > now) {
            if let Some(service) = config.service(&lease.service_id) {
                desired
                    .entry(pf_table_name(service))
                    .or_default()
                    .push(lease.source_ip);
            }
        }
        for service in &config.services {
            let table = pf_table_name(service);
            let current = self.table_addresses(service)?;
            let wanted: HashSet<IpAddr> = desired
                .get(&table)
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .collect();
            for address in current.difference(&wanted) {
                self.update_table(service, *address, "delete")?;
            }
            for address in wanted.difference(&current) {
                self.update_table(service, *address, "add")?;
            }
        }
        Ok(())
    }
}

fn render_reject_rule(script: &mut String, config: &Config, transport: Transport) {
    let ports = config
        .services
        .iter()
        .filter(|service| service.transport == transport)
        .map(|service| service.port.to_string())
        .collect::<Vec<_>>();
    if ports.is_empty() {
        return;
    }
    let protocol = transport_name(transport);
    let reject = match transport {
        Transport::Tcp => "tcp reset",
        Transport::Udp => "icmpx type port-unreachable",
    };
    script.push_str(&format!(
        "add rule inet {NFT_TABLE} inbound {protocol} dport {{ {} }} reject with {reject}\n",
        ports.join(", ")
    ));
}

fn set_for(transport: Transport, source: IpAddr) -> (&'static str, String) {
    let (set, address) = match (transport, source) {
        (Transport::Tcp, IpAddr::V4(address)) => ("allow_tcp4", address.to_string()),
        (Transport::Tcp, IpAddr::V6(address)) => ("allow_tcp6", address.to_string()),
        (Transport::Udp, IpAddr::V4(address)) => ("allow_udp4", address.to_string()),
        (Transport::Udp, IpAddr::V6(address)) => ("allow_udp6", address.to_string()),
    };
    (set, address)
}

fn pf_table_name(service: &ServiceConfig) -> String {
    let digest = Sha256::digest(service.id.as_bytes());
    format!(
        "pos_{}_{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        transport_name(service.transport),
        digest[0],
        digest[1],
        digest[2],
        digest[3],
        digest[4],
        digest[5]
    )
}

fn run_command(program: &str, args: &[&str], stdin: Option<&str>) -> Result<Output> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| Error::Command {
            program: program.to_owned(),
            details: error.to_string(),
        })?;
    if let Some(input) = stdin {
        if let Some(mut pipe) = child.stdin.take() {
            if let Err(error) = pipe.write_all(input.as_bytes()) {
                let _ = child.kill();
                let _ = child.wait();
                return Err(Error::Command {
                    program: program.to_owned(),
                    details: format!("failed to write command input: {error}"),
                });
            }
        }
    }
    let output = child.wait_with_output().map_err(|error| Error::Command {
        program: program.to_owned(),
        details: error.to_string(),
    })?;
    Ok(output)
}

fn ensure_pf_anchor_reference_position(main_rules: &str) -> Result<()> {
    // The top-level anchor listing omits nested names. Inspect the active
    // main rules for the full reference instead.
    let lines: Vec<&str> = main_rules.lines().collect();
    let anchor_line = lines
        .iter()
        .position(|line| line.contains(&format!("anchor \"{PF_ANCHOR}\"")))
        .ok_or_else(|| {
            Error::Firewall(format!(
                "PF anchor reference {PF_ANCHOR} is not in the active rules"
            ))
        })?;
    if lines[..anchor_line]
        .iter()
        .any(|line| line.contains("pass") && line.contains("quick"))
    {
        return Err(Error::Firewall(
            "PF guard anchor must appear before every pass quick rule".to_owned(),
        ));
    }
    Ok(())
}

fn ensure_replaceable_anchor_rules(existing_rules: &str) -> Result<()> {
    for line in existing_rules
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
    {
        if line.starts_with("block ") && line.contains(PF_RULE_LABEL) {
            continue;
        }
        if let Some(table_name) = line
            .strip_prefix("table <")
            .and_then(|table| table.strip_suffix("> persist"))
        {
            if table_name.starts_with("pos_tcp_") || table_name.starts_with("pos_udp_") {
                continue;
            }
        }
        return Err(Error::Firewall(format!(
            "refusing to replace PF anchor {PF_ANCHOR}: existing rules include content outside the product-os-port-knock namespace"
        )));
    }
    Ok(())
}

fn ensure_success(program: &str, output: Output) -> Result<()> {
    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        Err(Error::Command {
            program: program.to_owned(),
            details: format!("{}: {}", output.status, stderr.trim()),
        })
    }
}

/// Return the interval used by the PF expiry scheduler.
pub fn pf_sweep_interval() -> Duration {
    Duration::from_secs(5)
}

#[cfg(test)]
mod tests {
    use super::{
        ensure_pf_anchor_reference_position, ensure_replaceable_anchor_rules, PF_RULE_LABEL,
    };

    #[test]
    fn pf_reference_check_accepts_nested_anchor_in_active_rules() {
        let reference = "anchor \"com.product-os/port-knock\" all";
        assert!(ensure_pf_anchor_reference_position(&format!(
            "block drop in all\n{reference}\npass out all"
        ))
        .is_ok());
        assert!(ensure_pf_anchor_reference_position("anchor \"com.product-os\" all").is_err());
        assert!(
            ensure_pf_anchor_reference_position(&format!("pass in quick all\n{reference}"))
                .is_err()
        );
    }

    #[test]
    fn pf_install_only_replaces_empty_or_owned_anchor_rules() {
        assert!(ensure_replaceable_anchor_rules("").is_ok());
        assert!(ensure_replaceable_anchor_rules(&format!(
            "table <pos_tcp_abcdef> persist\nblock return-rst label \"{PF_RULE_LABEL}\""
        ))
        .is_ok());
        assert!(ensure_replaceable_anchor_rules("pass all").is_err());
        assert!(ensure_replaceable_anchor_rules(&format!(
            "block return-rst label \"{PF_RULE_LABEL}\"\npass all"
        ))
        .is_err());
    }
}
