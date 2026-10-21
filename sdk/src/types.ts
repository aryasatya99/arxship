/** Public resource shapes. Field names follow /api/v1 after a camelCase mapping. */

export type UserAccount = {
  userId: string;
};

export type Session = {
  userId: string;
  sessionToken: string;
  expiresUnix: number;
};

export type Drive = {
  driveId: string;
  name: string;
  ownerId: string;
  generation: string;
  createdAt: number;
  updatedAt: number;
};

export type DriveItem = {
  fileId: string | null;
  name: string;
  relativePath: string;
  kind: "file" | "folder";
  sizeBytes: number;
  versionId: string | null;
};

export type FileVersion = {
  versionId: string;
  sizeBytes: number;
  createdUnix: number;
  relativePath: string;
};

export type FileMutation = {
  driveId: string;
  fileId: string;
  generation: string;
  relativePath: string;
  versionId: string | null;
  sizeBytes: number;
  created: boolean;
};

export type FileContent = {
  bytes: Uint8Array;
  generation: string;
  versionId: string;
};

export type RangedContent = FileContent & {
  start: number;
  end: number;
  totalSize: number;
};

export type Page<T> = {
  items: T[];
  nextCursor: string | null;
};

export type ItemPage = Page<DriveItem> & {
  driveId: string;
  generation: string;
};

export type VersionPage = Page<FileVersion> & {
  driveId: string;
  generation: string;
  relativePath: string;
};

export type DriveChange = {
  fileId: string | null;
  relativePath: string;
  kind: "file" | "folder";
  mutation: string;
  versionId: string | null;
  operationId: string;
  actor: string;
  actorKind: "user";
  generationBefore: string;
  generationAfter: string;
  createdUnix: number;
};

export type ChangePage = {
  driveId: string;
  generation: string;
  changes: DriveChange[];
  nextCursor: string | null;
};

export type PageOptions = {
  cursor?: string;
  limit?: number;
};

export type MutationOptions = {
  expectedGeneration: string;
  expectedVersionId?: string;
  idempotencyKey?: string;
};
