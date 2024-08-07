use crate::{
    utils::{amount_u64_to_string, get_config},
    Miner,
};

impl Miner {
    pub async fn rewards(&self) -> Vec<u64> {
        let config = get_config(&self.rpc_client).await;
        let base_reward_rate = config.base_reward_rate;

        let mut s = format!(
            "{}: {} ORE",
            config.min_difficulty,
            amount_u64_to_string(base_reward_rate)
        )
        .to_string();
        let  mut reward_rates: Vec<u64> = vec![];
        for i in 1..32 {
            let reward_rate = base_reward_rate.saturating_mul(2u64.saturating_pow(i));
            reward_rates.push(reward_rate);
            s = format!(
                "{}\n{}: {} ORE",
                s,
                config.min_difficulty as u32 + i,
                amount_u64_to_string(reward_rate)
            );
        }
        tracing::info!("{}", s);

        reward_rates
    }

    pub async fn reward(&self, difficulty: u32) -> u64 {
        let config = get_config(&self.rpc_client).await;
        let base_reward_rate = config.base_reward_rate;

        base_reward_rate.saturating_mul(2u64.saturating_pow(difficulty))
    }
}
