import { deleteObject, getDownloadURL, ref, uploadBytes } from "firebase/storage";
import { storage } from "./firebase";

export type UploadedWorkspaceFile = {
  path: string;
  downloadUrl: string;
  contentType: string;
  size: number;
};

export async function uploadWorkspaceFile(
  uid: string,
  workspaceId: string,
  file: File
): Promise<UploadedWorkspaceFile> {
  if (!storage) throw new Error("Firebase Storage is not configured.");
  if (!uid.trim() || !workspaceId.trim()) throw new Error("A user and workspace are required.");
  if (file.size > 50 * 1024 * 1024) throw new Error("Workspace files must be 50 MB or smaller.");
  const safeName = file.name.replace(/[^a-zA-Z0-9._-]/g, "_").slice(-120) || "upload";
  const contentType = file.type || "application/octet-stream";
  const path = `users/${uid}/workspaces/${workspaceId}/uploads/${Date.now()}-${safeName}`;
  const target = ref(storage, path);
  await uploadBytes(target, file, { contentType });
  return { path, downloadUrl: await getDownloadURL(target), contentType, size: file.size };
}

export async function uploadProfilePhoto(
  uid: string,
  file: File
): Promise<UploadedWorkspaceFile> {
  if (!storage) throw new Error("Firebase Storage is not configured.");
  if (!uid.trim()) throw new Error("A signed-in user is required.");
  const safeName = file.name.replace(/[^a-zA-Z0-9._-]/g, "_").slice(-120) || "avatar";
  const contentType = file.type || "image/jpeg";
  if (!/^image\\/(jpeg|png|webp|gif)$/.test(contentType)) throw new Error("Choose a JPEG, PNG, WebP, or GIF profile image.");
  if (file.size > 5 * 1024 * 1024) throw new Error("Profile images must be 5 MB or smaller.");
  const path = `users/${uid}/profile/avatar-${Date.now()}-${safeName}`;
  const target = ref(storage, path);
  await uploadBytes(target, file, { contentType });
  return { path, downloadUrl: await getDownloadURL(target), contentType, size: file.size };
}

export async function deleteWorkspaceFile(path: string): Promise<void> {
  if (!storage) throw new Error("Firebase Storage is not configured.");
  await deleteObject(ref(storage, path));
}
