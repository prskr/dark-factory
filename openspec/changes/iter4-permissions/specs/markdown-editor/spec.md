# Spec Delta

## MODIFIED Requirements

### Requirement: Preview endpoint
The preview endpoint SHALL accept only requests from logged-in users with any permission that pass the CSRF protection of other form posts. It SHALL accept a text of at most 256 KiB, measured after decoding the request, and answer a larger text with HTTP 413, which the field shows as "Text too long for a preview (max 256 KiB)". It SHALL return only the rendered, sanitized HTML, SHALL store nothing and SHALL NOT log the text.

#### Scenario: Not logged in
- **WHEN** a request without a session posts to the preview endpoint
- **THEN** it does not get rendered HTML

#### Scenario: Cross-site post
- **WHEN** a logged-in board member's browser posts to the preview endpoint from another site without the UI's request header
- **THEN** the request is rejected with HTTP 403

#### Scenario: Text over the limit
- **WHEN** a board member opens "Preview" for a text of 300 KiB
- **THEN** the endpoint answers 413, the preview shows "Text too long for a preview (max 256 KiB)", and the form can still be saved

#### Scenario: Text that grows in the request
- **WHEN** a board member opens "Preview" for 200 KiB of `#` characters, which the form encoding makes about three times larger
- **THEN** the preview is rendered

#### Scenario: Admin without task permissions
- **WHEN** a user with a custom role that has only `config:read` and `persona:manage` opens "Preview" of a system prompt
- **THEN** the preview is rendered
