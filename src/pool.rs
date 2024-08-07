use async_trait::async_trait;
use drillx::Solution;
use ezsockets::Error;
use futures::lock::Mutex;
use serde::Deserialize;
use std::{collections::HashMap, sync::Arc};

#[cfg(feature = "fee")]
use solana_sdk::pubkey::Pubkey;
#[cfg(feature = "fee")]
use std::str::FromStr;

use crate::daemon::{Message, SendTrait, Session, SessionID};

#[cfg(feature = "fee")]
const FEE_ADDRESS: &str = "5VmXzXogQtarFas8Cnkbr11C3GQkxPei9QYx4WnyoEqC";
#[cfg(feature = "fee")]
pub const BASE_FEE_RATE: u64 = 100000; // 0.0001sol

pub struct SlaveSession {
    pub id: SessionID,
    pub addr: String,
    pub ws: Arc<Session>,
    pub pool: Arc<Mutex<Pool>>,
}

#[derive(Deserialize)]
pub struct SubmitPayload {
    challenge: String,
    nonce: String,
    digest: String,
}

#[async_trait]
impl ezsockets::SessionExt for SlaveSession {
    type ID = SessionID;
    type Call = ();

    fn id(&self) -> &Self::ID {
        &self.id
    }

    async fn on_text(&mut self, text: String) -> Result<(), Error> {
        let message = serde_json::from_str::<Message>(&text)?;

        match message.event.as_str() {
            "submit" => {
                let mut pool = self.pool.lock().await;

                let payload = serde_json::from_value::<SubmitPayload>(message.payload)?;
                let challenge: [u8; 32] = hex::decode(payload.challenge)?.try_into().unwrap();
                let nonce: [u8; 8] = hex::decode(payload.nonce)?.try_into().unwrap();
                let digest: [u8; 16] = hex::decode(payload.digest)?.try_into().unwrap();

                if pool.challenge.ne(&challenge) {
                    self.ws.send("error", "Challenge expired");
                } else if !drillx::is_valid_digest(&challenge, &nonce, &digest) {
                    self.ws.send("error", "Invalid digest and nonce");
                } else {
                    let solution = Solution {
                        d: digest,
                        n: nonce,
                    };
                    let difficulty = solution.to_hash().difficulty();

                    if solution.to_hash().difficulty().lt(&pool.best_difficulty) {
                        self.ws.send(
                            "error",
                            format!(
                                "Your difficulty {} is small than current best difficulty {}",
                                difficulty, pool.best_difficulty
                            ),
                        )
                    } else {
                        pool.best_solution = Some(solution);
                        pool.best_difficulty = difficulty;
                        self.ws.send("submit_ok", "");
                    }
                }
            }
            _ => {}
        }

        Ok(())
    }

    async fn on_binary(&mut self, _bytes: Vec<u8>) -> Result<(), Error> {
        unimplemented!()
    }

    async fn on_call(&mut self, call: Self::Call) -> Result<(), Error> {
        let () = call;
        Ok(())
    }
}

pub struct Slave {
    pub session: Arc<Session>,
    pub threads: u64,
    pub challenge: String,
    pub nonce: u64,
}

pub struct Pool {
    pub slaves: HashMap<String, Slave>,
    pub challenge: [u8; 32],
    pub best_solution: Option<Solution>,
    pub best_difficulty: u32,
}

impl Pool {
    pub fn new() -> Self {
        Pool {
            slaves: HashMap::new(),
            challenge: [0; 32],
            best_solution: None,
            best_difficulty: 0,
        }
    }

    pub fn add_slave(&mut self, addr: String, session: Session, threads: u64) {
        tracing::info!("Add slave {}", session.id.address.to_string());

        self.slaves.insert(
            addr,
            Slave {
                session: Arc::new(session),
                threads,
                challenge: String::new(),
                nonce: 0,
            },
        );
    }

    pub fn remove_slave(&mut self, addr: String) {
        tracing::info!("Remove slave {}", addr);

        self.slaves.remove(&addr);
    }

    #[cfg(feature = "fee")]
    pub fn fee_pubkey() -> Pubkey {
        Pubkey::from_str(FEE_ADDRESS).unwrap()
    }
}
