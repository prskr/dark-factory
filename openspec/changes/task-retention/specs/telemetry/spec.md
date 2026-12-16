# Spec Delta

## ADDED Requirements

### Requirement: Storage size instruments
The leader control plane SHALL report the gauges `df.storage.size` (unit By, attributes `kind` and `project`: stored content bytes, `kind` one of `transcript_blob`, `artifact`, `session_snapshot`) and `df.storage.table_size` (unit By, attribute `table`: on-disk size of each content table). Other replicas SHALL NOT report them.

#### Scenario: Artifacts of one project
- **WHEN** project `DF` holds artifacts of 3 MiB in total and the values were refreshed
- **THEN** the scrape on port 9464 shows `df_storage_size_bytes{kind="artifact",project="DF"}` with 3145728

#### Scenario: Non-leader replica
- **WHEN** Prometheus scrapes a replica that is not the leader
- **THEN** the scrape contains no `df_storage_size_bytes` and no `df_storage_table_size_bytes`

### Requirement: Storage sizes refreshed periodically
The storage gauges SHALL be computed by a query every 15 minutes and when a replica becomes leader, and a scrape SHALL return the last computed values without querying the database.

#### Scenario: Scrape between refreshes
- **WHEN** Prometheus scrapes every 30 seconds
- **THEN** the database runs the storage query at most once per 15 minutes

#### Scenario: Purge shrinks the value
- **WHEN** the purge removes 2 MiB of artifacts of project `DF`
- **THEN** within 15 minutes `df_storage_size_bytes{kind="artifact",project="DF"}` is 2 MiB lower
