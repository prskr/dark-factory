# Spec Delta

## MODIFIED Requirements

### Requirement: Image endpoint
`/tasks/{key}/artifacts/{name}/raw` SHALL serve an image artifact's bytes to signed-in users with `task:read`, with the stored `Content-Type`, `X-Content-Type-Options: nosniff`, `Content-Disposition: inline`, `Cache-Control: no-cache` and an `ETag` from the content hash, answering a matching `If-None-Match` with 304. A text artifact, an unknown name or an unknown task SHALL give 404.

#### Scenario: Screenshot
- **WHEN** a signed-in board member requests `/tasks/DF-21/artifacts/login.png/raw`
- **THEN** the PNG bytes are returned with `Content-Type: image/png` and `nosniff`

#### Scenario: Replaced image
- **WHEN** `login.png` was replaced and the browser revalidates with the old `ETag`
- **THEN** the new bytes are returned with a new `ETag`

#### Scenario: Not signed in
- **WHEN** a request without a session asks for the image
- **THEN** no image bytes are returned

#### Scenario: Text artifact
- **WHEN** `/tasks/DF-22/artifacts/findings.md/raw` is requested
- **THEN** the response is 404

#### Scenario: Controller opens a screenshot
- **WHEN** a user with only `controller` requests `/tasks/DF-21/artifacts/login.png/raw`
- **THEN** the PNG bytes are returned
