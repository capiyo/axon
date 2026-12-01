import { deleteObject, getDownloadURL, ref, uploadBytes, type StorageReference } from "firebase/storage";
import { storage } from "./firebase";

export type UploadedWorkspaceFile = {
  path: string;
  downloadUrl: string;
  contentType: string;
  size: number;
};

function safeFileName(name: string): string {
  return name.replace(/[^a-zA-Z0-9._-]/g, "_").slice(-120) || "upload";
}

export async function uploadWorkspaceFile(
  uid: string,
  workspaceId: string,
  localUri: string,
  fileName: string,
  contentType = "application/octet-stream"
): Promise<UploadedWorkspaceFile> {
  if (!storage) throw new Error("Firebase Storage is not configured.");
  if (!uid.trim() || !workspaceId.trim()) throw new Error("A user and workspace are required.");
  const response = await fetch(localUri);
  if (!response.ok) throw new Error("Could not read the selected local file.");
  const blob = await response.blob();
  if (blob.size > 50 * 1024 * 1024) throw new Error("Workspace files must be 50 MB or smaller.");
  const path = `users/${uid}/workspaces/${workspaceId}/uploads/${Date.now()}-${safeFileName(fileName)}`;
  const target = ref(storage, path);
  await uploadBytes(target, blob, { contentType });
  return { path, downloadUrl: await getDownloadURL(target), contentType, size: blob.size };
}

export async function uploadProfilePhoto(
  uid: string,
  localUri: string,
  fileName: string,
  contentType = "image/jpeg"
): Promise<UploadedWorkspaceFile> {
  if (!storage) throw new Error("Firebase Storage is not configured.");
  if (!uid.trim()) throw new Error("A signed-in user is required.");
  const response = await fetch(localUri);
  if (!response.ok) throw new Error("Could not read the selected profile image.");
  const blob = await response.blob();
  if (!/^image\/(jpeg|png|webp|gif)$/.test(contentType)) {
    throw new Error("Choose a JPEG, PNG, WebP, or GIF profile image.");
  }
  if (blob.size > 5 * 1024 * 1024) {
    throw new Error("Profile images must be 5 MB or smaller.");
  }
  const path = `users/${uid}/profile/avatar-${Date.now()}-${safeFileName(fileName)}`;
  const target = ref(storage, path);
  await uploadBytes(target, blob, { contentType });
  return { path, downloadUrl: await getDownloadURL(target), contentType, size: blob.size };
}

export async function deleteWorkspaceFile(path: string): Promise<void> {
  if (!storage) throw new Error("Firebase Storage is not configured.");
  const target: StorageReference = ref(storage, path);
  await deleteObject(target);
}
