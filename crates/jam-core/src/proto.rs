//! Wire messages. Gossip relays messages through other peers and only tells
//! us who *delivered* a message, not who wrote it, so every message is
//! signed by its author's endpoint key.

use iroh_base::{EndpointId, SecretKey, Signature};
use serde::{Deserialize, Serialize};

use crate::state::{Cell, Pattern, Stamp, author_tag};

pub const MAX_NAME_LEN: usize = 32;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Msg {
    /// A cell was toggled.
    Cell { row: u8, step: u8, cell: Cell },
    /// Tempo changed.
    Bpm { bpm: u16, stamp: Stamp },
    /// A live pad hit: played immediately by everyone, not stored.
    Hit { row: u8 },
    /// Display name announcement.
    Hello { name: String },
    /// Full replica, sent to new neighbours so late joiners converge.
    State(Pattern),
}

/// What is actually signed. `seq` makes every message unique, which matters
/// because gossip de-duplicates identical payloads.
#[derive(Serialize, Deserialize)]
struct Body {
    seq: u64,
    msg: Msg,
}

#[derive(Serialize, Deserialize)]
struct Signed {
    from: EndpointId,
    body: Vec<u8>,
    sig: Vec<u8>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum DecodeError {
    Malformed,
    BadSignature,
    /// A Cell/Bpm stamp claims a different author than the signer.
    ForgedStamp,
}

pub fn encode(secret: &SecretKey, seq: u64, msg: &Msg) -> Vec<u8> {
    let body = postcard::to_stdvec(&Body {
        seq,
        msg: msg.clone(),
    })
    .expect("serializable");
    let sig = secret.sign(&body).to_bytes().to_vec();
    postcard::to_stdvec(&Signed {
        from: secret.public(),
        body,
        sig,
    })
    .expect("serializable")
}

/// Verify and decode. Returns the authenticated author and message.
pub fn decode(bytes: &[u8]) -> Result<(EndpointId, Msg), DecodeError> {
    let signed: Signed = postcard::from_bytes(bytes).map_err(|_| DecodeError::Malformed)?;
    let sig: [u8; 64] = signed
        .sig
        .as_slice()
        .try_into()
        .map_err(|_| DecodeError::Malformed)?;
    signed
        .from
        .verify(&signed.body, &Signature::from_bytes(&sig))
        .map_err(|_| DecodeError::BadSignature)?;
    let body: Body = postcard::from_bytes(&signed.body).map_err(|_| DecodeError::Malformed)?;
    let tag = author_tag(&signed.from);
    match &body.msg {
        Msg::Cell { cell, .. } if cell.stamp.author != tag => return Err(DecodeError::ForgedStamp),
        Msg::Bpm { stamp, .. } if stamp.author != tag => return Err(DecodeError::ForgedStamp),
        _ => {}
    }
    Ok((signed.from, body.msg))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let key = SecretKey::generate();
        let msg = Msg::Hello { name: "yo".into() };
        let (from, got) = decode(&encode(&key, 1, &msg)).unwrap();
        assert_eq!(from, key.public());
        assert_eq!(got, msg);
    }

    #[test]
    fn same_message_twice_has_distinct_bytes() {
        let key = SecretKey::generate();
        let m = Msg::Hit { row: 0 };
        assert_ne!(encode(&key, 1, &m), encode(&key, 2, &m));
    }

    #[test]
    fn tampering_is_detected() {
        let key = SecretKey::generate();
        let mut bytes = encode(&key, 1, &Msg::Hit { row: 2 });
        let n = bytes.len();
        bytes[n - 70] ^= 1; // inside the body
        assert!(decode(&bytes).is_err());
    }

    #[test]
    fn stamps_must_belong_to_signer() {
        let key = SecretKey::generate();
        let other = SecretKey::generate();
        let forged = Msg::Cell {
            row: 0,
            step: 0,
            cell: Cell {
                on: true,
                stamp: Stamp {
                    counter: 1,
                    author: author_tag(&other.public()),
                },
            },
        };
        assert_eq!(
            decode(&encode(&key, 1, &forged)),
            Err(DecodeError::ForgedStamp)
        );
    }
}
