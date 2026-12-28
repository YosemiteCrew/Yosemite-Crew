CREATE TYPE "AuthProvider" AS ENUM ('cognito','firebase','supertokens');
CREATE TYPE "NotificationType" AS ENUM ('CHAT_MESSAGE','APPOINTMENTS','REMINDERS','PROMOTIONS','PAYMENTS');
CREATE TABLE "AuthUser" (
 id text PRIMARY KEY, "authProvider" "AuthProvider" NOT NULL, "providerUserId" text NOT NULL,
 email text NOT NULL, "parentId" text, "createdAt" timestamp(3) NOT NULL DEFAULT current_timestamp,
 "updatedAt" timestamp(3) NOT NULL DEFAULT current_timestamp
);
CREATE TABLE "Notification" (
 id text PRIMARY KEY, "userId" text NOT NULL, title text NOT NULL, body text NOT NULL,
 type "NotificationType" NOT NULL, enabled boolean NOT NULL DEFAULT true, "isSeen" boolean NOT NULL DEFAULT false,
 "archivedAt" timestamp(3), "createdAt" timestamp(3) NOT NULL DEFAULT current_timestamp, "updatedAt" timestamp(3) NOT NULL
);
CREATE INDEX "AuthUser_providerUserId_idx" ON "AuthUser" ("providerUserId");
CREATE INDEX "Notification_userId_idx" ON "Notification" ("userId");
INSERT INTO "AuthUser" (id,"authProvider","providerUserId",email,"parentId") VALUES
('one','supertokens','owner','one@example.invalid','first'),
('two','supertokens','other','two@example.invalid','second'),
('three','supertokens','empty','three@example.invalid','empty-box'),
('four','supertokens','unlinked','four@example.invalid',NULL);
INSERT INTO "Notification" VALUES
('a','first','Hello','Sample','CHAT_MESSAGE',true,false,NULL,'2024-01-03','2024-01-03'),
('b','first','Ångström','Δ → 🐾','APPOINTMENTS',false,false,NULL,'2024-01-05','2024-01-05'),
('c','first','Reminder','Line 1','REMINDERS',true,true,'2024-01-02 07:04:13.104','2024-01-01','2024-01-02'),
('d','first','Offer','Sample','PROMOTIONS',true,true,NULL,'2024-02-01','2024-02-01'),
('e','first','Notice','Sample','PAYMENTS',false,false,'2024-01-04','2024-01-02','2024-01-04'),
('foreign','second','Other','Hidden','REMINDERS',true,false,NULL,'2024-01-09','2024-01-09');
GRANT SELECT ON "AuthUser","Notification" TO test_app;
GRANT UPDATE ("isSeen", "archivedAt", "updatedAt") ON "Notification" TO test_app;
