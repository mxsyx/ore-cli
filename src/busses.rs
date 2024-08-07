use ore_api::{
    consts::{BUS_ADDRESSES, TOKEN_DECIMALS},
    state::Bus,
};
use ore_utils::AccountDeserialize;

use crate::Miner;

impl Miner {
    pub async fn busses(&self) -> Vec<serde_json::Value> {
        let client = self.rpc_client.clone();
        let mut busses: Vec<serde_json::Value> = vec![];
        for address in BUS_ADDRESSES.iter() {
            let data = client.get_account_data(address).await.unwrap();
            match Bus::try_from_bytes(&data) {
                Ok(bus) => {
                    let rewards = (bus.rewards as f64) / 10f64.powf(TOKEN_DECIMALS as f64);
                    tracing::info!("Bus {}: {:} ORE", bus.id, rewards);
                    busses.push(serde_json::json!({ "id": bus.id, "rewards": rewards }));
                }
                Err(_) => {}
            }
        }

        busses
    }
}
