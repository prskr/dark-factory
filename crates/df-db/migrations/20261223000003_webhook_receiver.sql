-- webhook-receiver design D8: one row per event the receiver delivered, so a redelivery is not
-- applied again, and the receiver's last status for the replicas that hold no stream.
CREATE TABLE webhook_deliveries (
    receiver_id text NOT NULL,
    event_id    text NOT NULL,
    outcome     text NOT NULL CHECK (outcome IN ('applied', 'rejected')),
    recorded_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (receiver_id, event_id)
);

CREATE INDEX webhook_deliveries_recorded_at ON webhook_deliveries (recorded_at);

CREATE TABLE webhook_receiver_status (
    singleton                 boolean PRIMARY KEY DEFAULT true CHECK (singleton),
    connected                 boolean NOT NULL,
    last_seen                 timestamptz NOT NULL,
    spool_events              bigint NOT NULL,
    spool_bytes               bigint NOT NULL,
    oldest_event              timestamptz,
    dropped_total             bigint NOT NULL,
    rejected_total            bigint NOT NULL,
    retention_max_age_seconds bigint NOT NULL,
    retention_max_bytes       bigint NOT NULL
);
