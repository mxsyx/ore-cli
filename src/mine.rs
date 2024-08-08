use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use colored::*;
use drillx::{
    equix::{self},
    Hash, Solution,
};
use futures::lock::Mutex;
use ore_api::{
    consts::{BUS_ADDRESSES, BUS_COUNT, EPOCH_DURATION},
    state::{Config, Proof},
};
use rand::Rng;
use serde_json::json;
use solana_program::pubkey::Pubkey;
use solana_rpc_client::spinner;
use solana_sdk::{
    signature::{Keypair, Signature},
    signer::Signer,
};

#[cfg(feature = "fee")]
use solana_sdk::system_instruction;
use tokio::sync::mpsc::Sender;

use crate::{
    args::MineArgs,
    daemon::{build_message, Message, SendTrait},
    pool::Pool,
    send_and_confirm::ComputeBudget,
    utils::{amount_u64_to_string, get_clock, get_config, get_proof_with_authority, proof_pubkey},
    Miner,
};

#[cfg(feature = "fee")]
use crate::pool::BASE_FEE_RATE;

impl Miner {
    pub async fn mine(&self, args: MineArgs, tx: Option<Arc<Sender<Message>>>) {
        // Register, if needed.
        let signer = self.signer();
        self.open().await;

        // Check num threads
        self.check_num_cores(args.threads);

        // Start mining loop
        loop {
            let proof = self.get_proof(&signer).await;

            // Calc cutoff time
            let cutoff_time = self.get_cutoff(proof, args.buffer_time).await;

            // Push new task event
            if let Some(ref tx) = tx {
                tx.send(build_message(
                    "new_task",
                    &json!({"cutoffTime": cutoff_time}),
                ))
                .await
                .unwrap();
            }

            // Run drillx
            let config = get_config(&self.rpc_client).await;
            let solution = Self::find_hash_par(
                proof,
                cutoff_time,
                args.threads,
                config.min_difficulty as u32,
            );
            let difficulty = solution.to_hash().difficulty();

            let signature = self.build_and_send_tx(&signer, &config, solution).await;

            match signature {
                Ok(signature) => {
                    let reward = self.reward(difficulty).await;
                    let value = self.records.insert(signature, reward, difficulty);

                    if let Some(ref tx) = tx {
                        tx.send(build_message("task_completed", &value))
                            .await
                            .unwrap();
                    }
                }
                Err(e) => {
                    if let Some(ref tx) = tx {
                        tx.send(build_message("error", &e.to_string()))
                            .await
                            .unwrap();
                    }
                }
            }
        }
    }

    pub async fn mine_as_pool(&self, pool: Arc<Mutex<Pool>>, tx: Arc<Sender<Message>>) {
        // Register, if needed.
        let signer = self.signer();
        self.open().await;

        loop {
            let mut pool_mutex = pool.lock().await;

            let proof = self.get_proof(&signer).await;
            let config = get_config(&self.rpc_client).await;

            pool_mutex.challenge = proof.challenge;

            let mut sum_threads = 0;
            for (_, slave) in pool_mutex.slaves.iter() {
                sum_threads += slave.threads;
            }
            tracing::info!("Total threads: {}", sum_threads);

            let per_units = if sum_threads.gt(&0u64) {
                u64::MAX.saturating_div(sum_threads)
            } else {
                u64::MAX
            };

            tx.send(build_message(
                "new_slave_task",
                &json!({
                    "challenge": hex::encode(proof.challenge),
                    "totalThreads": sum_threads,
                    "perUnits": per_units,
                    "minDifficulty": config.min_difficulty
                }),
            ))
            .await
            .unwrap();

            let mut nonce_start: u64 = 0;
            for (_, slave) in pool_mutex.slaves.iter() {
                tracing::info!("Send task to {}", slave.session.id.address.to_string());

                let nonce_end = nonce_start.saturating_add(slave.threads.saturating_mul(per_units));
                slave.session.send(
                    "mine",
                    json!({
                        "challenge": hex::encode(proof.challenge),
                        "min_difficulty": config.min_difficulty,
                        "nonce_start": nonce_start.to_string(),
                        "nonce_end": nonce_end.to_string(),
                    }),
                );
                nonce_start = nonce_end;
            }

            drop(pool_mutex);
            tokio::time::sleep(Duration::from_secs(60)).await;

            let mut pool_mutex = pool.lock().await;
            if let Some(solution) = pool_mutex.best_solution {
                pool_mutex.best_solution = None;
                pool_mutex.best_difficulty = 0;
                let signature = self.build_and_send_tx(&signer, &config, solution).await;
                tracing::info!(
                    "Found solution, best difficulty {}",
                    solution.to_hash().difficulty()
                );

                match signature {
                    // Write and push mine record
                    Ok(signature) => {
                        let difficulty = solution.to_hash().difficulty();
                        let reward = self.reward(difficulty).await;
                        let value = self.records.insert(signature, reward, difficulty);

                        tx.send(build_message("slave_task_completed", &value))
                            .await
                            .unwrap();
                    }
                    Err(e) => {
                        tx.send(build_message("error", &e.to_string()))
                            .await
                            .unwrap();
                    }
                }
            }
        }
    }

    // Fetch proof
    pub async fn get_proof(&self, signer: &Keypair) -> Proof {
        let proof = get_proof_with_authority(&self.rpc_client, signer.pubkey()).await;
        tracing::info!("Stake balance: {} ORE", amount_u64_to_string(proof.balance));

        proof
    }

    pub async fn build_and_send_tx(
        &self,
        signer: &Keypair,
        config: &Config,
        solution: Solution,
    ) -> solana_client::client_error::Result<Signature> {
        // Submit most difficult hash
        let mut compute_budget = 500_000;
        let mut ixs = vec![ore_api::instruction::auth(proof_pubkey(signer.pubkey()))];
        if self.should_reset(config.clone()).await && rand::thread_rng().gen_range(0..100).eq(&0) {
            compute_budget += 100_000;
            ixs.push(ore_api::instruction::reset(signer.pubkey()));
        }
        ixs.push(ore_api::instruction::mine(
            signer.pubkey(),
            signer.pubkey(),
            find_bus(),
            solution,
        ));

        // Add fee
        #[cfg(feature = "fee")]
        ixs.push(system_instruction::transfer(
            &signer.pubkey(),
            &Pool::fee_pubkey(),
            BASE_FEE_RATE * solution.to_hash().difficulty() as u64,
        ));

        self.send_and_confirm(&ixs, ComputeBudget::Fixed(compute_budget), false)
            .await
    }

    fn find_hash_par(
        proof: Proof,
        cutoff_time: u64,
        threads: u64,
        min_difficulty: u32,
    ) -> Solution {
        // Dispatch job to each thread
        let progress_bar = Arc::new(spinner::new_progress_bar());
        progress_bar.set_message("Mining...");
        let handles: Vec<_> = (0..threads)
            .map(|i| {
                std::thread::spawn({
                    let proof = proof.clone();
                    let progress_bar = progress_bar.clone();
                    let mut memory = equix::SolverMemory::new();
                    move || {
                        let timer = Instant::now();
                        let mut nonce = u64::MAX.saturating_div(threads).saturating_mul(i);
                        let mut best_nonce = nonce;
                        let mut best_difficulty = 0;
                        let mut best_hash = Hash::default();
                        loop {
                            // Create hash
                            if let Ok(hx) = drillx::hash_with_memory(
                                &mut memory,
                                &proof.challenge,
                                &nonce.to_le_bytes(),
                            ) {
                                let difficulty = hx.difficulty();
                                if difficulty.gt(&best_difficulty) {
                                    best_nonce = nonce;
                                    best_difficulty = difficulty;
                                    best_hash = hx;
                                }
                            }

                            // Exit if time has elapsed
                            if nonce % 100 == 0 {
                                if timer.elapsed().as_secs().ge(&cutoff_time) {
                                    if best_difficulty.gt(&min_difficulty) {
                                        // Mine until min difficulty has been met
                                        break;
                                    }
                                } else if i == 0 {
                                    progress_bar.set_message(format!(
                                        "Mining... ({} sec remaining)",
                                        cutoff_time.saturating_sub(timer.elapsed().as_secs()),
                                    ));
                                }
                            }

                            // Increment nonce
                            nonce += 1;
                        }

                        // Return the best nonce
                        (best_nonce, best_difficulty, best_hash)
                    }
                })
            })
            .collect();

        // Join handles and return best nonce
        let mut best_nonce = 0;
        let mut best_difficulty = 0;
        let mut best_hash = Hash::default();
        for h in handles {
            if let Ok((nonce, difficulty, hash)) = h.join() {
                if difficulty > best_difficulty {
                    best_difficulty = difficulty;
                    best_nonce = nonce;
                    best_hash = hash;
                }
            }
        }

        // Update log
        progress_bar.finish_with_message(format!(
            "Best hash: {} (difficulty: {})",
            bs58::encode(best_hash.h).into_string(),
            best_difficulty
        ));

        Solution::new(best_hash.d, best_nonce.to_le_bytes())
    }

    pub fn check_num_cores(&self, threads: u64) {
        // Check num threads
        let num_cores = num_cpus::get() as u64;
        if threads.gt(&num_cores) {
            tracing::info!(
                "{} Number of threads ({}) exceeds available cores ({})",
                "WARNING".bold().yellow(),
                threads,
                num_cores
            );
        }
    }

    async fn should_reset(&self, config: Config) -> bool {
        let clock = get_clock(&self.rpc_client).await;
        config
            .last_reset_at
            .saturating_add(EPOCH_DURATION)
            .saturating_sub(5) // Buffer
            .le(&clock.unix_timestamp)
    }

    async fn get_cutoff(&self, proof: Proof, buffer_time: u64) -> u64 {
        let clock = get_clock(&self.rpc_client).await;
        proof
            .last_hash_at
            .saturating_add(60)
            .saturating_sub(buffer_time as i64)
            .saturating_sub(clock.unix_timestamp)
            .max(0) as u64
    }
}

// TODO Pick a better strategy (avoid draining bus)
fn find_bus() -> Pubkey {
    let i = rand::thread_rng().gen_range(0..BUS_COUNT);
    BUS_ADDRESSES[i]
}
