type GoogleUser = { uid: string; displayName: string | null; email: string | null; photoURL: string | null };
import ModalFrame from "./ModalFrame";
import { GuestProfilePreview } from "../components/GuestPreview";

interface ProfileModalProps {
  user: GoogleUser;
  onClose: () => void;
  onSignOut: () => void;
  onAvatarChange: (file: File) => Promise<void>;
  avatarBusy: boolean;
  showGuestPreview?: boolean;
}

export default function ProfileModal({ user, onClose, onSignOut, onAvatarChange, avatarBusy, showGuestPreview = false }: ProfileModalProps) {
  return (
    <ModalFrame className="profile-overlay" role="dialog" ariaModal="true" ariaLabel="Profile and settings">
      <div className="profile-overlay-header"><strong>Profile & settings</strong><button type="button" onClick={onClose}>Close</button></div>
      <div className="profile-overlay-body">
        <div className="profile-identity">
          <div className="profile-avatar">{user.photoURL ? <img src={user.photoURL} alt="" /> : (user.displayName || user.email || "A").slice(0, 1).toUpperCase()}</div>
          <div className="profile-identity-copy"><strong>{user.displayName || user.email || "Future user"}</strong></div>
        </div>
        <label className="profile-avatar-upload">
          {avatarBusy ? "Uploading photo…" : "Change profile photo"}
          <input type="file" accept="image/*" disabled={avatarBusy} onChange={event => { const file = event.currentTarget.files?.[0]; if (file) void onAvatarChange(file); event.currentTarget.value = ""; }} />
        </label>
        <p className="profile-overlay-email">{user.email}</p>
        {showGuestPreview ? <GuestProfilePreview /> : null}
        <button type="button" className="signout-button" onClick={onSignOut}>Sign out</button>
      </div>
    </ModalFrame>
  );
}
