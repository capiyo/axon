import { deleteObject, getDownloadURL, ref, uploadBytes } from "firebase/storage";
import { storage } from "./firebase";

export type UploadedWorkspaceFile = {
  path: string;
  downloadUrl: string;
  contentType: string;
  size: number;
};

/** Upload a browser File into a user/workspace-scoped Firebase Storage path. */
export async function uploadWorkspaceFile(
  uid: string,
  workspaceId: string,
  file: File
): Promise<UploadedWorkspaceFile> {
  if (!storage) throw new Error("Firebase Storage is not configured.");
  if (!uid.trim() || !workspaceId.trim()) throw new Error("A user and workspace are required.");
  const safeName = file.name.replace(/[^a-zA-Z0-9._-]/g, "_").slice(-120) || "upload";
  const path = `users/${uid}/workspaces/${workspaceId}/uploads/${Date.now()}-${safeName}`;
  const target = ref(storage, path);
  await uploadBytes(target, file, { contentType: file.type || "application/octet-stream" });
  return {
    path,
    downloadUrl: await getDownloadURL(target),
    contentType: file.type || "application/octet-stream",
    size: file.size
  };
}

export async function deleteWorkspaceFile(path: string): Promise<void> {
  if (!storage) throw new Error("Firebase Storage is not configured.");
  await deleteObject(ref(storage, path));
}
