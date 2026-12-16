//! Network: `/proc/net/dev` counters, and the interface that carries traffic.
//!
//! The counters only grow; throughput is a difference between two reads over
//! the interface with the default route (falling back to the busiest one).

/// Byte counters for one interface, since boot.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Counters {
    pub iface: String,
    pub rx: u64,
    pub tx: u64,
}

/// What the interface's own files say: its address, link speed and whether
/// the carrier is up (`/sys/class/net/<iface>/`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Info {
    pub mac: String,
    pub link_bps: Option<u64>,
    pub up: bool,
    /// The interface's first global IPv4 address, when it has one.
    pub ipv4: Option<String>,
}

/// The link speed in bits per second, from the kernel's Mbps figure.
pub fn parse_speed(mbps: &str) -> Option<u64> {
    let mbps: u64 = mbps.trim().parse().ok()?;
    (mbps > 0).then_some(mbps * 1_000_000)
}

pub fn info(iface: &str) -> Option<Info> {
    let base = format!("/sys/class/net/{iface}");
    let mac = std::fs::read_to_string(format!("{base}/address"))
        .ok()?
        .trim()
        .to_string();
    if mac.is_empty() {
        return None;
    }
    let link_bps = std::fs::read_to_string(format!("{base}/speed"))
        .ok()
        .and_then(|s| parse_speed(&s));
    let up = std::fs::read_to_string(format!("{base}/operstate"))
        .map(|s| s.trim() == "up")
        .unwrap_or(true);
    Some(Info {
        mac,
        link_bps,
        up,
        ipv4: None,
    })
}

/// Throughput between two reads.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rate {
    pub rx_bps: f64,
    pub tx_bps: f64,
}

/// The first global IPv4 address in `ip -4 -o addr` output for one
/// interface. Loopback and link-local addresses are not what the page means.
pub fn parse_ipv4(output: &str) -> Option<String> {
    for line in output.lines() {
        let Some(at) = line.find("inet ") else {
            continue;
        };
        if line.contains("scope host") {
            continue;
        }
        let token = line[at + 5..].split_whitespace().next()?;
        let address = token.split('/').next()?;
        let octets: Vec<&str> = address.split('.').collect();
        if octets.len() == 4 && octets.iter().all(|part| part.parse::<u8>().is_ok()) {
            return Some(address.to_string());
        }
    }
    None
}

/// Ask iproute2 for the interface's IPv4 address (one short process, only
/// when the interface or its carrier changes, or after the cache ages out).
pub fn address(iface: &str) -> Option<String> {
    let out = std::process::Command::new("ip")
        .args(["-4", "-o", "addr", "show", "dev", iface])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
        .and_then(|text| parse_ipv4(&text))
}

/// Parse `/proc/net/dev`. The two header lines are skipped.
pub fn parse_dev(text: &str) -> Vec<Counters> {
    let mut out = Vec::new();

    for line in text.lines() {
        let Some((name, rest)) = line.split_once(':') else {
            continue;
        };
        let name = name.trim();
        if name.is_empty() || name == "face" {
            continue;
        }

        let values: Vec<u64> = rest
            .split_whitespace()
            .filter_map(|v| v.parse().ok())
            .collect();
        // Receive has 8 fields, then transmit has 8; rx bytes is [0], tx is [8].
        if values.len() < 16 {
            continue;
        }
        out.push(Counters {
            iface: name.to_string(),
            rx: values[0],
            tx: values[8],
        });
    }

    out
}

/// The interface with the default route (`Destination 00000000`), lowest
/// metric first, as `/proc/net/route` lists them.
pub fn default_iface(route: &str) -> Option<String> {
    let mut best: Option<(u64, String)> = None;

    for line in route.lines().skip(1) {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.len() < 7 || fields[1] != "00000000" {
            continue;
        }
        let metric = fields[6].parse::<u64>().unwrap_or(u64::MAX);
        if best.as_ref().is_none_or(|(m, _)| metric < *m) {
            best = Some((metric, fields[0].to_string()));
        }
    }

    best.map(|(_, iface)| iface)
}

/// One read: the default interface, or the busiest non-loopback one.
pub fn read() -> Option<Counters> {
    let dev = std::fs::read_to_string("/proc/net/dev").ok()?;
    let all = parse_dev(&dev);
    let route = std::fs::read_to_string("/proc/net/route").unwrap_or_default();
    let wanted = default_iface(&route);

    if let Some(name) = wanted {
        if let Some(c) = all.iter().find(|c| c.iface == name) {
            return Some(c.clone());
        }
    }

    all.into_iter()
        .filter(|c| c.iface != "lo")
        .max_by_key(|c| c.rx + c.tx)
}

/// Throughput between two reads taken `dt` seconds apart.
pub fn rate(prev: &Counters, next: &Counters, dt: f64) -> Option<Rate> {
    if prev.iface != next.iface || dt <= 0.0 {
        return None;
    }
    Some(Rate {
        rx_bps: next.rx.saturating_sub(prev.rx) as f64 / dt,
        tx_bps: next.tx.saturating_sub(prev.tx) as f64 / dt,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// This machine's `/proc/net/dev`.
    const DEV: &str = "\
Inter-|   Receive                                                |  Transmit
 face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets errs drop fifo colls carrier compressed
    lo: 49066222   98380    0    0    0     0          0         0 49066222   98380    0    0    0     0       0          0
  eno1: 549329469  635595    0 3776    0     0          0     22470 92991317  454447    0   15    0     0       0          0
 wlan0: 1987496   13838    0    0    0     0          0         0   243710    2177    0    0    0     0       0          0
";

    /// This machine's `/proc/net/route`.
    const ROUTE: &str = "\
Iface\tDestination\tGateway \tFlags\tRefCnt\tUse\tMetric\tMask\t\tMTU\tWindow\tIRTT
eno1\t00000000\tFE04A8C0\t0003\t0\t0\t100\t00000000\t0\t0\t0
wlan0\t00000000\tFE001FAC\t0003\t0\t0\t600\t00000000\t0\t0\t0
wlan0\t00001FAC\t00000000\t0001\t0\t0\t600\t00FFFFFF\t0\t0\t0
";

    #[test]
    fn counters_are_read_per_interface() {
        let all = parse_dev(DEV);
        assert_eq!(all.len(), 3);
        assert_eq!(all[1].iface, "eno1");
        assert_eq!(all[1].rx, 549_329_469);
        assert_eq!(all[1].tx, 92_991_317);
    }

    #[test]
    fn the_default_route_wins_by_lowest_metric() {
        assert_eq!(default_iface(ROUTE).as_deref(), Some("eno1"));
    }

    #[test]
    fn a_route_without_a_default_has_no_interface() {
        let route = "Iface\tDestination\tGateway\nwlan0\t00001FAC\t00000000\t0001\t0\t0\t600\n";
        assert_eq!(default_iface(route), None);
    }

    #[test]
    fn throughput_is_the_delta_over_time() {
        let before = parse_dev(DEV).remove(1);
        let after = Counters {
            iface: "eno1".into(),
            rx: before.rx + 2_000_000,
            tx: before.tx + 500_000,
        };
        let r = rate(&before, &after, 2.0).unwrap();
        assert!((r.rx_bps - 1_000_000.0).abs() < 1.0);
        assert!((r.tx_bps - 250_000.0).abs() < 1.0);

        assert!(rate(&before, &before, 1.0).unwrap().rx_bps == 0.0);
        assert!(rate(&before, &after, 0.0).is_none(), "no time, no rate");
    }

    #[test]
    fn different_interfaces_do_not_mix() {
        let a = Counters {
            iface: "eno1".into(),
            rx: 1,
            tx: 1,
        };
        let b = Counters {
            iface: "wlan0".into(),
            rx: 9,
            tx: 9,
        };
        assert!(rate(&a, &b, 1.0).is_none());
    }

    #[test]
    fn a_zero_or_missing_speed_is_no_link() {
        assert_eq!(parse_speed("1000\n"), Some(1_000_000_000));
        assert_eq!(parse_speed("-1"), None);
        assert_eq!(parse_speed("0"), None);
        assert_eq!(parse_speed("nonsense"), None);
    }

    #[test]
    fn this_machine_has_an_interface() {
        let c = read().expect("/proc/net/dev is readable");
        assert!(!c.iface.is_empty());
    }
}

#[cfg(test)]
mod ip_tests {
    use super::*;

    #[test]
    fn first_global_inet_is_the_address() {
        let out = "2: eno1    inet 192.168.4.71/24 brd 192.168.4.255 scope global dynamic eno1\n";
        assert_eq!(parse_ipv4(out).as_deref(), Some("192.168.4.71"));
    }

    #[test]
    fn loopback_and_garbage_are_none() {
        assert_eq!(
            parse_ipv4("1: lo    inet 127.0.0.1/8 scope host lo\n"),
            None
        );
        assert_eq!(parse_ipv4(""), None);
        assert_eq!(parse_ipv4("2: eno1    inet6 fe80::1/64 scope link\n"), None);
    }
}
