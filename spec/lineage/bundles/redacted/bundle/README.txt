withsay lineage: evidence bundle

Withsay changes no model and deletes nothing. This page draws what one ledger recorded. An empty space is not evidence of absence.

lineage.json    the document (schema withsay-lineage/1).
lineage.html    the same document as one offline page. It is an unsigned rendering.
                This bundle is redacted: it holds no receipts.jsonl and no local.json.
proofs.json     the newest checkpoint (a signed note), the trusted keys, and an inclusion proof
                for each receipt the checkpoint covers; receipts after it are listed as unanchored.
                The ledger index of each receipt and the ledger origin are in this file.

Check it, offline:
  withsay lineage --check-bundle <this directory> [--key <trusted public key>]
Without --key the keys listed in proofs.json are used; that does not show they are the ledger's own.
The check carries, and does not re-check: input.entries, input.log_sha256, input.checkpoints_sha256, input.local_sha256, all of ledger, every evidence[].chain, nodes[].seq and nodes[].row, aggregate and boundary nodes, folded, the count of other versions of a source name.
