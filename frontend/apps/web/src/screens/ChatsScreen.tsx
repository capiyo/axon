import type { ReactNode } from "react";
interface ChatsScreenProps { children: ReactNode; }
export default function ChatsScreen({ children }: ChatsScreenProps) {
  return <section className="future-destination future-sessions-screen" aria-label="Sessions screen">{children}</section>;
}
