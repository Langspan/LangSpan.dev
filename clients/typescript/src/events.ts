import type { Event } from "./records.ts";
import type { SwarmEnd, SwarmExitReason } from "./values.ts";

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
  reason?: SwarmExitReason;
  swarm_id: string;
  member: string;
}

export interface SwarmEnded {
  type: "swarm_ended";
  swarm_id: string;
  end: SwarmEnd;
}

type SwarmEvent = SwarmMemberRebound | SwarmMemberExited | SwarmEnded;

export function isSwarmEvent<T extends SwarmEvent["type"]>(
  event: Event,
  type: T,
): event is Event & Extract<SwarmEvent, { type: T }> {
  return event.type === type;
}
