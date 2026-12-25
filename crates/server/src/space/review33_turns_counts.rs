//! Third review, of the mend 96c2227. What strangers send is counted by issuer,
//! by space, and by network and space, in tables of 256 each. This plays a crowd
//! from many networks that names many more spaces than a table holds, with
//! names it repeats and names it uses once, and looks at whoever is not of it.
//!
//! It holds, as does that another spelling of an issuer is another issuer who
//! has to answer for it, and gets nobody who is known a second share.

use super::memory::{SpaceMemory, Unlisted};
use crate::oauth::hold;
use solarpds_syntax::Did;
use std::net::IpAddr;

/// Numbers that look random and are the same each time.
struct Dice(u64);

impl Dice {
    /// One of the first `n` numbers.
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

/// A network, by its number.
fn network(n: u64) -> IpAddr {
    IpAddr::from([20, (n >> 16) as u8, (n >> 8) as u8, n as u8])
}

/// Word of a write by a stranger. In how many seconds they are to come back, if
/// they are not heard.
fn send(memory: &SpaceMemory, issuer: &str, space: &str, from: u64, now_ms: u64) -> Option<u64> {
    let sent = Unlisted {
        issuer,
        space,
        writes: false,
        from: Some(network(from)),
    };
    hold(&memory.writes).count_unlisted(&sent, now_ms)
}

/// A crowd sends 20,000 notices in an hour, from as many networks and about as
/// many spaces as is said. Every hundredth notice is of somebody else, who comes
/// for the first time, from a network of the crowd's or from one of their own,
/// about a space that the crowd leaves alone. How many of the crowd's were
/// heard, and how many of the others were not.
fn play(seed: u64, networks: u64, spaces: u64, issuers: u64) -> (u32, u32) {
    let memory = SpaceMemory::new();
    let mut dice = Dice(seed);
    let (mut heard, mut kept_out) = (0, 0);
    for n in 0..20_000u64 {
        let now = 1_000 + n * 170;
        // A third of the crowd's names it never uses again.
        let mut one = |of: u64| match dice.below(3) {
            0 => 1_000_000 + n,
            _ => dice.below(of),
        };
        let (issuer, space, from) = (one(issuers), one(spaces), dice.below(networks));
        let issuer = format!("did:plc:crowd{issuer}");
        let space = format!("at://did:plc:crowd/space/com.example.room/{space}");
        heard += u32::from(send(&memory, &issuer, &space, from, now).is_none());
        if n % 100 == 99 {
            let new = format!("did:plc:new{n}");
            let quiet = format!("at://did:plc:ann/space/com.example.room/{}", n / 100 % 20);
            let from = [dice.below(networks), 500_000 + n][(n / 100 % 2) as usize];
            kept_out += u32::from(send(&memory, &new, &quiet, from, now).is_some());
        }
    }
    (heard, kept_out)
}

#[test]
fn a_crowd_that_names_many_spaces_keeps_nobody_else_out() {
    for (networks, spaces, issuers) in [
        (1, 1_000, 1_000),
        (4, 300, 300),
        (300, 1_000, 5_000),
        (1_000, 257, 100),
        (5_000, 5_000, 5_000),
    ] {
        for seed in [1, 77] {
            let (heard, kept_out) = play(seed, networks, spaces, issuers);
            assert!(heard > 0);
            assert_eq!(kept_out, 0, "{networks} {spaces} {issuers} {seed}");
        }
    }
}

/// The same crowd does not get a space that it has filled forgotten, so as to
/// send more about it: what one space costs has its end.
#[test]
fn a_crowd_does_not_have_a_full_space_forgotten() {
    let memory = SpaceMemory::new();
    let full = "at://did:plc:ann/space/com.example.room/full";
    let mut heard = 0;
    for n in 0..20_000u64 {
        let now = 1_000 + n * 150;
        let own = format!("did:plc:own{}", n / 50);
        heard += u32::from(send(&memory, &own, full, n % 400, now).is_none());
        let other = format!("at://did:plc:crowd/space/com.example.room/{}", n % 3_000);
        send(
            &memory,
            &format!("did:plc:other{n}"),
            &other,
            n % 7_000,
            now,
        );
    }
    assert_eq!(heard, 600);
}

/// Of the ways to write an issuer otherwise those are no DID, or have no
/// document anywhere, that do not come to a domain in letters of another size.
#[test]
fn an_issuer_can_be_spelled_otherwise_only_in_the_letters_of_a_domain() {
    let document = |did: &str| {
        Did::new(did).ok()?;
        let at = crate::oauth::Directory::usual().document(did)?;
        Some(at.url().to_owned())
    };
    let plc = "did:plc:ewvi7nxzyoun6zhxrhs64oiz";
    assert!(document(plc).is_some());
    for other in [
        "did:plc:EWVI7NXZYOUN6ZHXRHS64OIZ",
        "did:PLC:ewvi7nxzyoun6zhxrhs64oiz",
        "DID:plc:ewvi7nxzyoun6zhxrhs64oiz",
        "did:plc:%65wvi7nxzyoun6zhxrhs64oiz",
        "did:plc:ewvi7nxzyoun6zhxrhs64oiz#atproto",
        " did:plc:ewvi7nxzyoun6zhxrhs64oiz",
        "did:plc:ewvi7nxzyoun6zhxrhs64oiz.",
        "did:web:cat.test.",
        "did:web:cat%2Etest",
        "did:web:cat.test%3A443",
        "did:web:cat.test:",
        "did:web:cat.test:one",
    ] {
        assert_eq!(document(other), None, "{other}");
    }
    let at = |host: &str| Some(format!("https://{host}/.well-known/did.json"));
    assert_eq!(document("did:web:cat.test"), at("cat.test"));
    assert_eq!(document("did:web:CAT.test"), at("CAT.test"));
}
