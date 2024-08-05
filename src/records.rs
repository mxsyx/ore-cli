use chrono::Utc;
use serde::{Deserialize, Serialize};
use sled::Db;
use solana_sdk::signature::Signature;

#[derive(Serialize, Deserialize)]
pub struct MineRecord {
    pub signature: String,
    pub reward: u64,
    pub difficulty: u32,
    pub time: String,
}

pub struct Records {
    db: Db,
}

impl Records {
    pub fn new() -> Self {
        Self {
            db: sled::open("./records").unwrap(),
        }
    }

    pub fn insert(&self, signature: Signature, reward: u64, difficulty: u32) -> MineRecord {
        let now = Utc::now();
        let record = MineRecord {
            signature: signature.to_string(),
            reward,
            difficulty,
            time: now.to_string(),
        };
        let key = format!("{}", now.timestamp());
        let value = serde_json::to_string(&record).expect("Unable to serialize");

        self.db.insert(key, value.as_str()).unwrap();
        self.db.flush().unwrap();

        record
    }

    pub fn find(
        &self,
        page: usize,
        limit: usize,
        after: String,
        before: String,
    ) -> (Vec<MineRecord>, usize) {
        let items = self
            .db
            .range(after.as_str()..before.as_str())
            .rev()
            .skip((page - 1) * limit)
            .take(limit);
        let count = self.db.range(after.as_str()..before.as_str()).count();
        
        let mut records: Vec<MineRecord> = vec![];

        for item in items {
            let (_, value) = item.unwrap();
            let record: MineRecord = serde_json::from_slice(&value).unwrap();
            records.push(record);
        }

        (records, count)
    }
}
