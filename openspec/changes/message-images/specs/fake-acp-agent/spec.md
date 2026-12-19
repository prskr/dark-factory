# Spec Delta

## ADDED Requirements

### Requirement: Image prompt capability and recorded prompt content
The fake agent SHALL be able to advertise `promptCapabilities.image` in its `initialize` response, switched by the script, and SHALL record the content blocks of every prompt it receives, so a test can assert them and their order.

#### Scenario: Advertise image support
- **WHEN** a script turns image prompt support on
- **THEN** the `initialize` response holds `promptCapabilities.image: true`

#### Scenario: Record the prompt blocks
- **WHEN** a prompt carries a text block followed by an image block
- **THEN** the fake agent records both in that order

#### Scenario: Images unsupported by default
- **WHEN** a script turns image prompt support off
- **THEN** the `initialize` response holds no image prompt capability
