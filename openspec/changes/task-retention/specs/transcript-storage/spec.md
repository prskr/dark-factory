# Spec Delta

## ADDED Requirements

### Requirement: Unreferenced blobs are deleted
When the content of a deleted task is purged, the control plane SHALL delete every blob that task referred to (from transcript events or stored tool results) that no other task refers to. A blob stored concurrently by another run SHALL NOT be lost. While replicas that do not record blob references may still run (a rolling update), blobs SHALL be kept and deleted once no such replica runs.

#### Scenario: Image only in the deleted task
- **WHEN** an image was posted only in `DF-1` and `DF-1` is purged
- **THEN** the blob store no longer holds that image

#### Scenario: Image shared with another task
- **WHEN** the same image appears in the transcripts of `DF-1` and `DF-2` and `DF-1` is purged
- **THEN** the blob store still returns the image for `DF-2`

#### Scenario: Image in another task's tool result
- **WHEN** the same image is in a transcript event of `DF-1` and in a stored tool result of running `DF-2`, and `DF-1` is purged
- **THEN** a retried call of `DF-2` still gets the image from its stored result
