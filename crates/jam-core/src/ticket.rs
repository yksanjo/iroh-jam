use std::{fmt, str::FromStr};

use iroh_base::EndpointAddr;
use iroh_tickets::{ParseError, Ticket};
use serde::{Deserialize, Serialize};

/// A gossip topic plus a few peers to bootstrap from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct JamTicket {
    pub topic: [u8; 32],
    pub peers: Vec<EndpointAddr>,
}

#[derive(Serialize, Deserialize)]
enum Wire {
    V1(JamTicket),
}

impl Ticket for JamTicket {
    const KIND: &'static str = "jam";

    fn encode_bytes(&self) -> Vec<u8> {
        postcard::to_stdvec(&Wire::V1(self.clone())).expect("serializable")
    }

    fn decode_bytes(bytes: &[u8]) -> Result<Self, ParseError> {
        let Wire::V1(t) = postcard::from_bytes(bytes)?;
        Ok(t)
    }
}

impl FromStr for JamTicket {
    type Err = ParseError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ticket::decode_string(s.trim().trim_start_matches('#'))
    }
}

impl fmt::Display for JamTicket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&Ticket::encode_string(self))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iroh_base::SecretKey;

    #[test]
    fn round_trip_accepts_url_fragment() {
        let t = JamTicket {
            topic: [3; 32],
            peers: vec![EndpointAddr::new(SecretKey::generate().public())],
        };
        assert_eq!(format!("#{t}").parse::<JamTicket>().unwrap(), t);
    }
}
