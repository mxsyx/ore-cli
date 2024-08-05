use std::str::FromStr;

use solana_sdk::pubkey::Pubkey;

const FEE_ADDRESS: &str = "AVh7oK65ELvBso7vTz7rpDY7gYJxFFd1wBk7gms9iiNP";
pub const  BASE_FEE_RATE: u64 = 100000;  // 0.0001sol

pub struct Pool {}

impl Pool {
    // pub fn new() -> Self {
    //     Pool {}
    // }

    pub fn fee_pubkey() -> Pubkey {
        Pubkey::from_str(FEE_ADDRESS).unwrap()
    }
}
