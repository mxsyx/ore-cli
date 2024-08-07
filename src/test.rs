#[cfg(test)]
mod test {
    use drillx::Solution;

    #[test]
    pub fn check_diffculty() {
        let digest = hex::decode("703c95575e75b282c55e41ce215596dc").unwrap();
        let nonce = hex::decode("9c38000000000070").unwrap();
        let solution = Solution::new(digest.try_into().unwrap(), nonce.try_into().unwrap());
        tracing::info!("{}", solution.to_hash().difficulty());
    }


    #[tokio::test]
    async fn test() {
    }
}
