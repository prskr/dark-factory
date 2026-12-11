-- The deadline of the gateway's hold on a `network-access` request (egress-held-connections
-- design D3): while it is in the future, an agent connection waits for the decision. Set from the
-- gateway's denial report, never cleared (an elapsed deadline means nothing is held).

ALTER TABLE agent_requests ADD COLUMN held_until TIMESTAMPTZ;
