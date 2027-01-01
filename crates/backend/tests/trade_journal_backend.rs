mod mock_finam {
    include!("common/mock_finam.rs");
}
mod mock_alor {
    include!("common/mock_alor.rs");
}

use desk_backend::trades::TradeJournalQuery;
use desk_backend::DeskBackend;
use serde_json::json;

#[tokio::test]
async fn trade_journal_syncs_finam_and_alor_dedupes_and_computes_fifo_pnl() {
    let finam = mock_finam::start_mock().await;
    let alor = mock_alor::start_mock().await;

    let b = DeskBackend::in_memory(false);
    b.add_connection(
        &json!({
            "connectionId": "finam-j",
            "brokerId": "finam",
            "mode": "sandbox",
            "label": "Финам тест",
            "token": "finam-secret-XYZ",
            "endpoint": finam.base_url,
        })
        .to_string(),
    )
    .unwrap();
    b.add_connection(
        &json!({
            "connectionId": "alor-j",
            "brokerId": "alor",
            "mode": "sandbox",
            "label": "Алор тест",
            "token": "alor-refresh-XYZ",
            "endpoint": alor.base_url,
            "authEndpoint": alor.base_url,
        })
        .to_string(),
    )
    .unwrap();

    // Sync specific mock accounts (hermetic, no external network calls).
    let sync_finam = b.sync_trades(Some("finam-j:finam:A12345")).await.unwrap();
    assert_eq!(sync_finam["written"].as_u64().unwrap(), 2);
    let sync_alor = b
        .sync_trades(Some("alor-j:alor:MOEX:D12345"))
        .await
        .unwrap();
    assert_eq!(sync_alor["written"].as_u64().unwrap(), 1);

    // Second sync is idempotent (deduped by accountKey + tradeId).
    let _sync_again = b.sync_trades(Some("finam-j:finam:A12345")).await.unwrap();

    let finam_res = b
        .trade_journal(&TradeJournalQuery {
            account_key: Some("finam-j:finam:A12345".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    let finam_items = finam_res["items"].as_array().unwrap();
    assert_eq!(finam_items.len(), 2);
    // Newest first: FT-1002 (sell 10 @ 105.00, fee 0.30) closes FT-1001 (buy 10 @ 100.00, fee 0.30)
    // Realized P&L = 10 * (105 - 100) - 0.30 - 0.30 = 49.40
    assert_eq!(finam_items[0]["tradeId"], "FT-1002");
    assert_eq!(finam_items[0]["source"], "finam:trades");
    assert_eq!(finam_items[0]["realizedPnl"], "49.40");
    assert_eq!(finam_items[1]["tradeId"], "FT-1001");
    assert!(finam_items[1]["realizedPnl"].is_null());
    assert_eq!(finam_res["summary"]["closedRoundTrips"], 1);
    assert_eq!(
        finam_res["summary"]["realizedPnlByCurrency"]["RUB"],
        "49.40"
    );
    assert_eq!(finam_res["summary"]["totalFeesByCurrency"]["RUB"], "0.60");

    // Alor account has its own isolated fill AT-2001.
    let alor_res = b
        .trade_journal(&TradeJournalQuery {
            account_key: Some("alor-j:alor:MOEX:D12345".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    let alor_items = alor_res["items"].as_array().unwrap();
    assert_eq!(alor_items.len(), 1);
    assert_eq!(alor_items[0]["tradeId"], "AT-2001");
    assert_eq!(alor_items[0]["source"], "alor:trades");

    // All-accounts view combines both brokers without losing isolation.
    let all_res = b
        .trade_journal(&TradeJournalQuery::default())
        .await
        .unwrap();
    assert_eq!(all_res["items"].as_array().unwrap().len(), 3);

    // Instrument filter works across all accounts.
    let filtered = b
        .trade_journal(&TradeJournalQuery {
            instrument: Some("NONEXISTENT".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(filtered["items"].as_array().unwrap().len(), 0);
}
