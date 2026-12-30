# Spec Delta

## ADDED Requirements

### Requirement: Image prompts and harness support
The runtime SHALL read `promptCapabilities.image` from the harness's `initialize` response. When it is true, an image content block of a prompt SHALL be sent to the harness as an ACP image block (base64 bytes and MIME type). Otherwise the runtime SHALL replace each image block with a text block naming the image, emit a `harness.image_unsupported` notice, and continue the run.

#### Scenario: Harness with image support
- **WHEN** the harness advertises `promptCapabilities.image` in its `initialize` response and a prompt carries a PNG
- **THEN** the `session/prompt` request holds an ACP image block with the PNG's bytes and MIME type

#### Scenario: Harness without image support
- **WHEN** the harness advertises no image prompt capability and a prompt carries an image
- **THEN** the `session/prompt` request holds a text block naming the image and a `harness.image_unsupported` notice is emitted

#### Scenario: Capability read from initialize
- **WHEN** the harness's `initialize` response omits `promptCapabilities.image`
- **THEN** the runtime treats images as unsupported and does not send an image block

#### Scenario: Text and image in one prompt
- **WHEN** a turn's input holds a text and an image block from the same message
- **THEN** the `session/prompt` request holds the text block before the image block
