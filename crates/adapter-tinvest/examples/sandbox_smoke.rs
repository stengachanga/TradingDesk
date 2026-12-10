use desk_adapter_tinvest::sandbox_snapshot;

#[tokio::main]
async fn main() {
    match sandbox_snapshot().await {
        Ok(snapshot) => {
            println!(
                "sandbox accounts={} opened_now={}",
                snapshot.account_count, snapshot.opened_account
            );
            match snapshot.sber {
                Some(share) => println!(
                    "instrument {} venue={} class={} lot={} name={}",
                    share.ticker, share.venue, share.class_code, share.lot, share.name
                ),
                None => println!("instrument SBER on TQBR was not in the search result"),
            }
            match snapshot.last {
                Some(last) => println!(
                    "last {} venue={} price={}",
                    last.ticker,
                    last.venue,
                    last.price.as_str()
                ),
                None => println!("last price missing"),
            }
            println!("daily candles={}", snapshot.daily_candles);
        }
        Err(err) => {
            eprintln!("sandbox smoke failed: {err}");
            std::process::exit(1);
        }
    }
}
