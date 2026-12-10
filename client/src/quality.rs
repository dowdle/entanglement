//! The connection's quality as the server measures it (stage 10.3): the
//! server sends `key=value` pairs every two seconds (round trips in ms,
//! rates in kbit/s); the window's menu shows them.
//!
//! SPDX-License-Identifier: GPL-3.0-or-later

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Quality {
    /// The last round trip, and the lowest of recent ones (ms).
    pub rtt: Option<f64>,
    pub rtt_low: Option<f64>,
    /// Recent throughput (kbit/s), and whether it is "more than".
    pub throughput: Option<(f64, bool)>,
    /// What the server sent lately (kbit/s).
    pub sending: Option<f64>,
    /// The picture quality in effect, and whether chosen automatically.
    pub picture: Option<(&'static str, bool)>,
}

impl Quality {
    pub fn parse(text: &str) -> Quality {
        let mut q = Quality::default();
        let mut more = false;
        let mut throughput = None;
        for pair in text.split(';') {
            let Some((k, v)) = pair.split_once('=') else { continue };
            let n = v.parse::<f64>().ok().filter(|n| n.is_finite() && *n >= 0.0);
            match k {
                "rtt" => q.rtt = n,
                "rtt_low" => q.rtt_low = n,
                "throughput" => throughput = n,
                "throughput_more" => more = v == "yes",
                "sending" => q.sending = n,
                "picture" => {
                    let (name, auto) = v.strip_prefix("auto-").map_or((v, false), |n| (n, true));
                    q.picture = match name {
                        "best" => Some(("Best", auto)),
                        "balanced" => Some(("Balanced", auto)),
                        "less" => Some(("Less Data", auto)),
                        _ => None,
                    };
                }
                _ => {}
            }
        }
        q.throughput = throughput.map(|t| (t, more));
        q
    }

    /// A word for the connection, and what it means.
    pub fn verdict(&self) -> (&'static str, &'static str) {
        let Some(rtt) = self.rtt else { return ("Measuring", "The server measures the connection every second.") };
        let slow_video = self.throughput.is_some_and(|(t, more)| !more && t < 3000.0);
        match rtt {
            r if r < 40.0 && !slow_video => ("Good", "Typing and the pointer respond at once."),
            r if r < 40.0 => ("Good for office work", "Responds at once, but moving pictures need more than this connection gets through."),
            r if r < 120.0 => ("Usable", "Typing and the pointer respond with a slight delay."),
            _ => ("Slow", "Typing and the pointer respond late. A wired connection, or one closer to the server, helps."),
        }
    }

    /// Rows for the window: title and value.
    pub fn rows(&self) -> Vec<(&'static str, String)> {
        let rtt = match (self.rtt, self.rtt_low) {
            (Some(r), Some(l)) if r > l * 1.5 + 2.0 => format!("{} (lately as low as {})", ms(r), ms(l)),
            (Some(r), _) => ms(r),
            (None, _) => "not measured yet".into(),
        };
        let throughput = match self.throughput {
            Some((t, true)) => format!("more than {}", rate(t)),
            Some((t, false)) => format!("about {}", rate(t)),
            None => "not measured yet (it is measured when the screen changes a lot)".into(),
        };
        let picture = match self.picture {
            Some((name, true)) => format!("{name} (chosen automatically)"),
            Some((name, false)) => name.to_string(),
            None => "—".into(),
        };
        vec![("Round trip", rtt), ("Throughput", throughput), ("Sending now", self.sending.map_or("—".into(), rate)), ("Picture quality", picture)]
    }
}

fn ms(v: f64) -> String {
    if v < 10.0 { format!("{v:.1} ms") } else { format!("{v:.0} ms") }
}

/// A rate in kbit/s, in words.
pub fn rate(kbit: f64) -> String {
    match kbit {
        k if k >= 10_000.0 => format!("{:.0} Mbit/s", k / 1000.0),
        k if k >= 1000.0 => format!("{:.1} Mbit/s", k / 1000.0),
        k => format!("{k:.0} kbit/s"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses() {
        let q = Quality::parse("rtt=12.4;rtt_low=9.0;throughput=400000;throughput_more=yes;sending=1234;new=1;bad");
        assert_eq!(q, Quality { rtt: Some(12.4), rtt_low: Some(9.0), throughput: Some((400_000.0, true)), sending: Some(1234.0), picture: None });
        assert_eq!(Quality::parse("picture=auto-less").rows()[3].1, "Less Data (chosen automatically)");
        assert_eq!(Quality::parse("picture=best").rows()[3].1, "Best");
        assert_eq!(q.verdict().0, "Good");
        let rows = q.rows();
        assert_eq!(rows[0].1, "12 ms");
        assert_eq!(rows[1].1, "more than 400 Mbit/s");
        assert_eq!(rows[2].1, "1.2 Mbit/s");
        let q = Quality::parse("rtt=150;rtt_low=60;throughput=2500;sending=-5");
        assert_eq!(q.sending, None);
        assert_eq!(q.verdict().0, "Slow");
        assert_eq!(q.rows()[0].1, "150 ms (lately as low as 60 ms)");
        assert_eq!(q.rows()[1].1, "about 2.5 Mbit/s");
        assert_eq!(Quality::parse("rtt=20;throughput=2500").verdict().0, "Good for office work");
        assert_eq!(Quality::parse("sending=0").verdict().0, "Measuring");
    }
}
