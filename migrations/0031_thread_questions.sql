-- A reply belongs to the last question already posted in its thread.
ALTER TABLE mm_threads DROP CONSTRAINT mm_threads_pkey;
ALTER TABLE mm_threads ADD COLUMN sent_ms bigint NOT NULL DEFAULT 0;
CREATE INDEX mm_thread_questions ON mm_threads(root, sent_ms DESC, question DESC);
