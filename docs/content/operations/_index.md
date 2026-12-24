---
title: Operations
weight: 7
---

- [Upgrades](upgrades.md): moving to a new release and what cannot be rolled back.
- [Backup and restore](backup.md): what holds state and how to save it.
- [Secret stores](secret-stores.md): the Kubernetes store, secret store plugins, the read cache and
  the default store for generated secrets.
- [Troubleshooting](troubleshooting.md): runs that do not start or end unexpectedly.
- [Several instances in one cluster](multiple-instances.md): production and dev side by side.
- [Private sandbox images](private-sandbox-images.md): image pull secrets for sandbox pods.
- [Image builds](image-builds.md): build namespace, push Secret, registry and the settings that let a project build its image from its repository.
- [Task retention](task-retention.md): the optional automatic deletion of closed tasks and archived chats, what stays and what is removed, and rolling back after the artifact move.
- [Sandbox nodes and resources](sandbox-nodes-and-resources.md): dedicated nodes, spreading, sandbox size and anti-affinity of the control plane and gateway.
- [Webhook receiver](webhook-receiver.md): the webhook receiver takes forge webhooks in public, so the control plane can stay private (optional).
