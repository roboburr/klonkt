import db from '../config/database.js';

export const deletePost = db.transaction((id) => {
  db.prepare('DELETE FROM comments WHERE post_id = ?').run(id);
  try { db.prepare('DELETE FROM posts_fts WHERE post_id = ?').run(id); } catch { /* FTS is optioneel */ }
  return db.prepare('DELETE FROM posts WHERE id = ?').run(id);
});
