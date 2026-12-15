import type { Event } from "./records.ts";
import type { Stamp, SwarmEnd, SwarmExitReason, U64 } from "./values.ts";

export interface HeadlessMemberJoined {
  type: "headless_member_joined";
  swarm_id: string;
  session_id: string;
  lead: boolean;
  at: Stamp;
}

export interface SwarmMemberRequested {
  type: "swarm_member_requested";
  swarm_id: string;
  by: string;
  host: string;
  session_id: string;
  at: Stamp;
  wall_ms: U64 | null;
}

export interface SwarmMemberUnstarted {
  type: "swarm_member_unstarted";
  swarm_id: string;
  member: string;
  reason: string;
}

export interface SwarmJoinObserved {
  type: "swarm_join_observed";
  swarm_id: string;
  session_id: string;
  host_event: string;
  at: Stamp;
}

export interface SwarmMemberRebound {
  type: "swarm_member_rebound";
  swarm_id: string;
  member: string;
  pane_id: string;
  from: string;
  to: string;
}

export interface SwarmMemberExited {
  type: "swarm_member_exited";
  notify_lead?: boolean;
  reason?: SwarmExitReason;
  swarm_id: string;
  member: string;
}

export interface SwarmPaneClosed {
  type: "swarm_pane_closed";
  swarm_id: string;
  member: string;
}

export interface SwarmEnded {
  type: "swarm_ended";
  swarm_id: string;
  end: SwarmEnd;
}

type SwarmEvent = HeadlessMemberJoined | SwarmJoinObserved | SwarmMemberRequested | SwarmMemberUnstarted | SwarmMemberRebound | SwarmMemberExited | SwarmPaneClosed | SwarmEnded;

export function isSwarmEvent<T extends SwarmEvent["type"]>(
  event: Event,
  type: T,
): event is Event & Extract<SwarmEvent, { type: T }> {
  return event.type === type;
}
