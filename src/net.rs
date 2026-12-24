//! Web requests that somebody else chose the address of: a flow's web request, a webhook, a link
//! preview, a file an agent wants sent.
//!
//! On your PC they may go anywhere, n8n on the same computer included. On a server they may not
//! reach the machine itself or the cloud's own inside addresses: those hand out keys to whoever
//! asks from there.

use std::net::{IpAddr, Ipv6Addr};
use std::time::Duration;

use ureq::Agent;
use ureq::config::ConfigBuilder;
use ureq::typestate::AgentScope;
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{DefaultConnector, NextTimeout};

pub fn agent(secs: u64) -> Agent {
    build(Agent::config_builder().timeout_global(Some(Duration::from_secs(secs))))
}

pub fn build(c: ConfigBuilder<AgentScope>) -> Agent {
    let c = c.build();
    if cfg!(feature = "desktop") { c.into() } else { Agent::with_parts(c, DefaultConnector::default(), Outside::default()) }
}

/// Looks names up like always, then drops every address that isn't outside.
#[derive(Debug, Default)]
struct Outside(DefaultResolver);

impl Resolver for Outside {
    fn resolve(&self, uri: &ureq::http::Uri, config: &ureq::config::Config, timeout: NextTimeout) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let found = self.0.resolve(uri, config, timeout)?;
        let mut ok = self.empty();
        for a in found.iter().filter(|a| !inside(a.ip())) {
            ok.push(*a);
        }
        if ok.is_empty() { Err(ureq::Error::HostNotFound) } else { Ok(ok) }
    }
}

/// This machine, or an address that only means something inside a cloud (its settings service,
/// Fly's private network). A home network (192.168…) is fine: that's where a home server's n8n is.
pub fn inside(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => v.is_loopback() || v.is_link_local() || v.is_unspecified() || v.is_multicast() || v.is_broadcast(),
        IpAddr::V6(v) => match v.to_ipv4_mapped() {
            Some(v4) => inside(IpAddr::V4(v4)),
            None => v.is_loopback() || v.is_unspecified() || v.is_multicast() || v.is_unicast_link_local() || cloud6(v),
        },
    }
}

fn cloud6(v: Ipv6Addr) -> bool {
    let s = v.segments();
    // Fly's network between your machines, and the AWS and Google settings services
    s[0] == 0xfdaa || (s[0] == 0xfd00 && s[1] == 0x0ec2) || (s[0] == 0xfd20 && s[1] == 0x00ce)
}

/// Only your own network can reach this address, so a server elsewhere can't call it for you.
pub fn at_home(url: &str) -> bool {
    let Ok(uri) = url.parse::<ureq::http::Uri>() else { return false };
    let host = uri.host().unwrap_or("").trim_start_matches('[').trim_end_matches(']').to_lowercase();
    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(v)) => v.is_private() || inside(v.into()),
        Ok(IpAddr::V6(v)) => v.is_unique_local() || inside(v.into()),
        // a bare name ("nas") or one only a home network knows
        Err(_) => !host.contains('.') || [".local", ".lan", ".home", ".internal", ".localhost"].iter().any(|e| host.ends_with(e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_server_keeps_out_of_its_own_inside() {
        for a in ["127.0.0.1", "169.254.169.254", "0.0.0.0", "::1", "::ffff:127.0.0.1", "::ffff:169.254.169.254", "fe80::1", "fdaa:0:1::3", "fd00:ec2::254", "fd20:ce::254"] {
            assert!(inside(a.parse().unwrap()), "{a}");
        }
        for a in ["1.1.1.1", "192.168.1.20", "10.0.0.5", "2606:4700::1111", "fd12:3456::1"] {
            assert!(!inside(a.parse().unwrap()), "{a}");
        }
        let a = Agent::with_parts(Agent::config_builder().timeout_global(Some(Duration::from_secs(3))).build(), DefaultConnector::default(), Outside::default());
        assert!(matches!(a.get("http://127.0.0.1:9/").call(), Err(ureq::Error::HostNotFound)));
        assert!(matches!(a.get("http://localhost:9/").call(), Err(ureq::Error::HostNotFound)));
    }

    #[test]
    fn webhooks_at_home_stay_with_the_pc() {
        for a in ["http://localhost:5678/hook", "http://127.0.0.1/x", "http://192.168.1.5:5678/x", "http://nas:80/", "http://n8n.local/x", "http://[::1]:3/"] {
            assert!(at_home(a), "{a}");
        }
        for a in ["https://hooks.example.com/x", "https://8.8.8.8/x"] {
            assert!(!at_home(a), "{a}");
        }
    }
}
