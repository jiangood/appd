import { useEffect, useRef, useState } from "react";
import type { CoreView } from "../core";
import { type Announcement, currentStates, onAnnouncement, settledAnnouncements } from "../announce";

const MESSAGE_LIFETIME = 10_000;

type Message = { id: number; text: string };

/**
 * Two live regions, out of sight, that tell a screen reader when an App
 * settles, or what an `announce` reports: politely, or at once for Failed.
 */
export function Announcer({ view }: { view: CoreView }) {
  const states = useRef<ReturnType<typeof currentStates> | null>(null);
  const nextId = useRef(0);
  const [polite, setPolite] = useState<Message[]>([]);
  const [urgent, setUrgent] = useState<Message[]>([]);

  const say = ({ text, isUrgent }: Announcement) => {
    const message = { id: nextId.current++, text };
    const setMessages = isUrgent ? setUrgent : setPolite;
    setMessages((messages) => [...messages, message]);
    setTimeout(() => setMessages((messages) => messages.filter((other) => other !== message)), MESSAGE_LIFETIME);
  };

  useEffect(() => {
    if (!states.current) {
      states.current = currentStates(view);
      return;
    }
    settledAnnouncements(states.current, view).forEach(say);
  }, [view.statuses]);

  useEffect(() => onAnnouncement(say), []);

  return (
    <>
      <div className="visuallyHidden" role="status" aria-live="polite">
        {polite.map((message) => (
          <p key={message.id}>{message.text}</p>
        ))}
      </div>
      <div className="visuallyHidden" role="alert" aria-live="assertive">
        {urgent.map((message) => (
          <p key={message.id}>{message.text}</p>
        ))}
      </div>
    </>
  );
}
