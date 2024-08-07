use async_trait::async_trait;
use chrono::Utc;
use ezsockets::{CloseFrame, Error, Request, Server, Socket};
use futures::lock::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::fmt;
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::task::JoinHandle;

use crate::pool::{Pool, SlaveSession};
use crate::priority_fee::get_latest_priority_fee;
use crate::utils::get_url_param;
use crate::Miner;

#[derive(Clone, Copy, Debug)]
pub enum SessionOrigin {
    Admin,
    Slave,
}

#[derive(Clone, Copy, Debug)]
pub struct SessionID {
    pub origin: SessionOrigin,
    pub address: SocketAddr,
}

impl fmt::Display for SessionID {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self.origin {
            SessionOrigin::Admin => write!(f, "Admin"),
            SessionOrigin::Slave => write!(f, "Slave"),
        }
    }
}

pub type Session = ezsockets::Session<SessionID, ()>;

#[derive(Deserialize)]
struct MinePayload {
    threads: Option<u64>,
    #[serde(rename = "bufferTime")]
    buffer_time: Option<u64>,
}

#[derive(Deserialize)]
struct ClaimPayload {
    amount: Option<f64>,
    to: Option<String>,
}

#[derive(Deserialize)]
struct StakePayload {
    amount: Option<f64>,
    sender: Option<String>,
}

#[derive(Deserialize)]
struct RecordsPayload {
    page: Option<usize>,
    limit: Option<usize>,
    after: Option<String>,
    before: Option<String>,
}

#[derive(Deserialize)]
struct BenchmarkPayload {
    threads: Option<u64>,
}

fn handle_mine(control_session: &AdminSession, message: Message) -> Result<JoinHandle<()>, Error> {
    let miner = Arc::clone(&control_session.miner);
    let ws = Arc::clone(&control_session.ws);

    let payload = serde_json::from_value::<MinePayload>(message.payload)?;

    ws.send("mine", "ok".to_string());

    Ok(control_session.miner.rt.spawn(async move {
        miner
            .mine(
                crate::MineArgs {
                    threads: payload.threads.unwrap_or(1),
                    buffer_time: payload.buffer_time.unwrap_or(60),
                    nonce_start: None,
                    nonce_end: None,
                },
                Some(ws),
            )
            .await;
    }))
}

async fn handle_balance(control_session: &AdminSession) {
    let (token_balance, proof_balance) = control_session
        .miner
        .balance(crate::BalanceArgs { address: None })
        .await;
    control_session.ws.send(
        "balance",
        json!({"tokenBalance": token_balance, "proofBalance": proof_balance}),
    );
}

async fn handle_claim(control_session: &AdminSession, message: Message) -> Result<(), Error> {
    let payload = serde_json::from_value::<ClaimPayload>(message.payload)?;

    let (amount, signature) = control_session
        .miner
        .claim(crate::ClaimArgs {
            amount: payload.amount,
            to: payload.to,
        })
        .await;

    control_session.ws.send(
        "claim",
        json!({
            "amount": amount,
            "signature": signature.map(|s| s.to_string()).unwrap_or_else(String::new),
        }),
    );

    Ok(())
}

async fn handle_stake(control_session: &AdminSession, message: Message) -> Result<(), Error> {
    let payload = serde_json::from_value::<StakePayload>(message.payload)?;

    let (amount, signature) = control_session
        .miner
        .stake(crate::StakeArgs {
            amount: payload.amount,
            sender: payload.sender,
        })
        .await;

    control_session.ws.send(
        "stake",
        json!({
            "amount": amount,
            "signature": signature.map(|s| s.to_string()).unwrap_or_else(String::new),
        }),
    );

    Ok(())
}

async fn handle_config(control_session: &AdminSession) {
    let config = control_session.miner.config().await;
    control_session.ws.send("config", config);
}

async fn handle_busses(control_session: &AdminSession) {
    let busses = control_session.miner.busses().await;
    control_session.ws.send("busses", busses);
}

async fn handle_rewards(control_session: &AdminSession) {
    let rewards = control_session.miner.rewards().await;
    control_session.ws.send("rewards", rewards);
}

async fn handle_records(control_session: &AdminSession, message: Message) -> Result<(), Error> {
    let payload = serde_json::from_value::<RecordsPayload>(message.payload)?;

    let (records, count) = control_session.miner.records.find(
        payload.page.unwrap_or(1),
        payload.limit.unwrap_or(20),
        payload.after.unwrap_or_default(),
        payload.before.unwrap_or(Utc::now().timestamp().to_string()),
    );

    control_session
        .ws
        .send("records", json!({ "records": records, "count": count }));

    Ok(())
}

async fn handle_account(control_session: &AdminSession) {
    let (proof_address, token_balance, proof_balance) = control_session.miner.account().await;
    control_session.ws.send(
        "account",
        json!({"proofAddress": proof_address, "tokenBalance": token_balance, "proofBalance": proof_balance}),
    );
}

fn handle_benchmark(
    control_session: &AdminSession,
    message: Message,
) -> Result<JoinHandle<()>, Error> {
    let miner = Arc::clone(&control_session.miner);
    let ws = Arc::clone(&control_session.ws);
    let tasks = Arc::clone(&control_session.tasks);

    let payload = serde_json::from_value::<BenchmarkPayload>(message.payload)?;

    Ok(control_session.miner.rt.spawn(async move {
        miner
            .benchmark(
                crate::BenchmarkArgs {
                    threads: payload.threads.unwrap_or(1),
                },
                Some(ws),
            )
            .await;
        tasks.lock().await.benchmark.take();
    }))
}

async fn handle_priority_fee(control_session: &AdminSession) {
    let priority_fee = get_latest_priority_fee().await.unwrap_or([0, 0, 0]);

    control_session.ws.send("priority_fee", priority_fee);
}

async fn handle_network(control_session: &AdminSession) {
    let rpc = control_session.miner.rpc_client.url();
    let priority_fee = control_session.miner.priority_fee.clone();

    control_session.ws.send(
        "network",
        json!({ "rpc": rpc, "priorityFee": priority_fee }),
    );
}

struct Daemon {
    miner: Arc<Miner>,
    tasks: Arc<Mutex<Tasks>>,
    pool: Arc<Mutex<Pool>>,
}

#[async_trait]
impl ezsockets::ServerExt for Daemon {
    type Session = AdminSession;
    type Call = ();

    async fn on_connect(
        &mut self,
        socket: Socket,
        request: Request,
        address: SocketAddr,
    ) -> Result<Session, Option<CloseFrame>> {
        let addr = address.to_string();
        let uri = request.uri();

        if uri.path().eq("/pool") {
            tracing::info!("Slave {} connected", addr);

            let id = SessionID {
                origin: SessionOrigin::Slave,
                address,
            };
            let session = Session::create(
                |ws| SlaveSession {
                    id,
                    addr: addr.clone(),
                    ws: Arc::new(ws),
                    pool: Arc::clone(&self.pool),
                },
                id,
                socket,
            );
            let threads = get_url_param(uri.query().unwrap_or_default(), "threads")
                .unwrap_or("1".to_string())
                .parse::<u64>()
                .unwrap();
            self.pool
                .lock()
                .await
                .add_slave(addr, session.clone(), threads);

            Ok(session)
        } else {
            tracing::info!("Admin connected {}", addr);

            let id = SessionID {
                origin: SessionOrigin::Admin,
                address,
            };
            let session = Session::create(
                |ws| AdminSession {
                    id,
                    ws: Arc::new(ws),
                    miner: Arc::clone(&self.miner),
                    tasks: Arc::clone(&self.tasks),
                },
                id,
                socket,
            );

            let task = self.tasks.lock().await;
            session.send(
                "ready",
                json!({
                    "status": if task.mine.is_some() { "mining" } else { "stopped" },
                }),
            );

            Ok(session)
        }
    }

    async fn on_disconnect(
        &mut self,
        id: <Self::Session as ezsockets::SessionExt>::ID,
        _reason: Result<Option<CloseFrame>, Error>,
    ) -> Result<(), Error> {
        match id.origin {
            SessionOrigin::Admin => {
                tracing::info!("Admin disconnected {}", id.address);
            }
            SessionOrigin::Slave => {
                tracing::info!("Slave disconnected {}", id.address);
                self.pool.lock().await.remove_slave(id.address.to_string());
            }
        }

        Ok(())
    }

    async fn on_call(&mut self, call: Self::Call) -> Result<(), Error> {
        let () = call;
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
pub struct Message {
    pub event: String,
    pub payload: serde_json::Value,
}

pub struct Tasks {
    mine: Option<JoinHandle<()>>,
    benchmark: Option<JoinHandle<()>>,
}

pub struct AdminSession {
    id: SessionID,
    ws: Arc<Session>,
    miner: Arc<Miner>,
    tasks: Arc<Mutex<Tasks>>,
}

#[async_trait]
impl ezsockets::SessionExt for AdminSession {
    type ID = SessionID;
    type Call = ();

    fn id(&self) -> &Self::ID {
        &self.id
    }

    async fn on_text(&mut self, text: String) -> Result<(), Error> {
        let message = serde_json::from_str::<Message>(&text)?;

        match message.event.as_str() {
            "mine" => {
                let mut tasks = self.tasks.lock().await;
                if tasks.mine.is_some() {
                    self.ws.send("error", "Mine already running".to_string());
                } else {
                    tasks.mine = handle_mine(self, message).ok();
                }
            }
            "stop_mine" => {
                let mut tasks = self.tasks.lock().await;
                if let Some(task) = tasks.mine.take() {
                    task.abort();
                    self.ws.send("mine_stopped", "");
                }
            }
            "balance" => {
                handle_balance(self).await;
            }
            "claim" => {
                handle_claim(self, message).await?;
            }
            "stake" => {
                handle_stake(self, message).await?;
            }
            "config" => {
                handle_config(self).await;
            }
            "busses" => {
                handle_busses(self).await;
            }
            "rewards" => {
                handle_rewards(self).await;
            }
            "records" => {
                handle_records(self, message).await?;
            }
            "benchmark" => {
                let mut tasks = self.tasks.lock().await;
                if tasks.benchmark.is_some() {
                    self.ws
                        .send("error", "Benchmark already running".to_string());
                } else {
                    tasks.benchmark = handle_benchmark(self, message).ok();
                }
            }
            "account" => {
                handle_account(self).await;
            }
            "priority_fee" => {
                handle_priority_fee(self).await;
            }
            "network" => {
                handle_network(self).await;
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

pub trait SendTrait {
    fn send<T: Serialize>(&self, event: &str, payload: T);
}

impl SendTrait for Session {
    fn send<T: Serialize>(&self, event: &str, payload: T) {
        if self.alive() {
            let message = Message {
                event: event.to_string(),
                payload: serde_json::to_value(payload).unwrap(),
            };
            self.text(serde_json::to_string(&message).unwrap()).unwrap();
        }
    }
}

pub async fn run_daemon(args: crate::DaemonArgs, miner: Arc<Miner>) {
    let address = format!("{}:{}", args.host, args.port);
    tracing::info!("Listening on ws://{}", address);

    let pool = Arc::new(Mutex::new(Pool::new()));

    if args.pool {
        let miner_clone = Arc::clone(&miner);
        let pool_clone = Arc::clone(&pool);
        miner.rt.spawn(async move {
            miner_clone.mine_as_pool(pool_clone).await;
        });
    }

    let (server, _) = Server::create(|_| Daemon {
        miner,
        tasks: Arc::new(Mutex::new(Tasks {
            mine: None,
            benchmark: None,
        })),
        pool,
    });
    ezsockets::tungstenite::run(server, address).await.unwrap();
}
