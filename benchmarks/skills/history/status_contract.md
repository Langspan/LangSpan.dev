# Default-status contract

Default `status` is a read. It emits no events. In the serialized outcome, keep active lease records in the existing `state.leases` map, keyed by their original lease IDs. Exclude completed, expired and invalidated records from that map.

Report the number of excluded records for each owning session in `summary.closed_admissions`. Use the exact registered session IDs as keys and nonnegative integer counts as values. Omit owners with zero excluded records. When all counts are zero, an absent field and an empty map are equivalent.

With the same set of workspaces, sessions, active leases and paths, serialized status size must grow by at most the space needed for the counts and a small constant margin. The controller allows 128 bytes of additional overhead when a fixed four owners' closed histories grow from dozens to hundreds of records. Preserve existing active lease details and repeatable read behavior.
