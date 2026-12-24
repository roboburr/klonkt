/**
 * Een actor die niet meer bestaat (shaer-5k8g): weg met wat van HEM was.
 *
 * Eén functie voor twee gevallen: iemand elders stuurt een Delete van zichzelf,
 * of een lid van deze server heft zijn account op.
 *
 * Wat blijft is wat hij iemand persoonlijk schreef. Een gesprek is van iedereen
 * die erin zit (Barts besluit, 17-12): hij houdt ermee op, en dat maakt niet
 * ongedaan wat er bij de ander ligt.
 */
import db from '../config/database.js';

// Waar een actor-uri in staat, en dan is de hele rij van of over hem.
const BY_ACTOR = [
  ['ap_timeline', 'author_uri'], ['poll_votes', 'actor_uri'],
  ['ap_followers', 'actor_uri'], ['ap_following', 'actor_uri'], ['ap_library_followers', 'actor_uri'], ['ap_video_followers', 'actor_uri'],
  ['ap_pending_follows', 'follower_uri'], ['ap_pending_outgoing_follows', 'target_uri'],
  ['ap_follow_reviews', 'follower_uri'], ['ap_follow_reviews', 'ward_uri'], ['ap_follow_reviews', 'target_uri'],
  ['ap_door_follows', 'friend_uri'], ['ap_door_subscribers', 'actor_uri'],
  ['ap_guardian_offers', 'candidate_uri'], ['ap_guardian_offers', 'ward_uri'],
  ['ap_gate_requests', 'ward_uri'], ['ap_gated_reviews', 'ward_uri'], ['ap_gated_sent', 'ward_uri'],
  ['owa_tokens', 'actor_uri'],
];

let _keep, _drop;
/**
 * Wat iemand deelde uit de tijdlijnen halen; met `noteId` alleen dat ene bericht.
 *
 * De rij staat er alleen doordat hij het deelde (een bericht van iemand die je
 * volgt krijgt zijn naam er niet bij). Heb je er zelf iets mee gedaan, dan is hij
 * ook van jou: dan blijft hij, zonder "gedeeld door".
 */
export function dropBoosts(handle, noteId = null) {
  if (!handle) return 0;
  const which = 'reblog_handle = @handle AND (@noteId IS NULL OR id = @noteId)';
  const mine = `(COALESCE(boosted, 0) = 1 OR COALESCE(liked, 0) = 1
    OR EXISTS (SELECT 1 FROM ap_my_reactions r WHERE r.site_slug = ap_timeline.slug AND r.target_uri = ap_timeline.id))`;
  _keep ||= db.prepare(`UPDATE ap_timeline SET reblog_name = NULL, reblog_handle = NULL, reblog_icon = NULL, reblog_emoji_json = NULL
    WHERE ${which} AND ${mine}`);
  _drop ||= db.prepare(`DELETE FROM ap_timeline WHERE ${which}`);
  _keep.run({ handle, noteId });
  return _drop.run({ handle, noteId }).changes;
}

let _run;
function run() {
  if (_run) return _run;
  const del = BY_ACTOR.map(([table, column]) => db.prepare(`DELETE FROM ${table} WHERE ${column} = ?`));
  // Alleen wat openbaar of voor volgers was. Een hulpvraag blijft altijd, ook als
  // hij ooit anders is opgeslagen: wie een kind onder druk zet kan hem laten wissen.
  const messages = db.prepare(`DELETE FROM ap_mentions WHERE actor_uri = ? AND IFNULL(help_request, 0) = 0
    AND COALESCE(visibility, 'direct') <> 'direct'`);
  const replies = db.prepare("DELETE FROM ap_interactions WHERE actor_uri = ? AND COALESCE(visibility, 'public') <> 'direct'");
  // Wat iemand deelde staat in de tijdlijn onder de schrijver, met de naam van de
  // deler erbij. Zonder hem was het er nooit gekomen.
  const handles = db.prepare(`SELECT handle FROM ap_following WHERE actor_uri = @uri AND handle IS NOT NULL
    UNION SELECT handle FROM ap_followers WHERE actor_uri = @uri AND handle IS NOT NULL`);
  // Zijn kinderen bestaan nog, hij niet: de relatie van de guardian-kant gaat weg.
  const wards = db.prepare("DELETE FROM ap_guardianships WHERE role = 'guardian' AND other_uri = ?");
  // Andersom alleen als er een andere guardian overblijft. De laatste weghalen is
  // het kind zelfstandig verklaren (FEP-633c 3.4), en dat beslist een Delete niet.
  const guardians = db.prepare(`DELETE FROM ap_guardianships WHERE role = 'ward' AND other_uri = ? AND EXISTS (
    SELECT 1 FROM ap_guardianships o WHERE o.slug = ap_guardianships.slug AND o.role = 'ward'
      AND o.status = 'accepted' AND o.other_uri <> ap_guardianships.other_uri)`);
  _run = db.transaction((uri) => {
    let n = 0;
    for (const { handle } of handles.all({ uri })) n += dropBoosts(handle);
    for (const s of [...del, messages, replies, wards, guardians]) n += s.run(uri).changes;
    return n;
  });
  return _run;
}

/** @returns {number} hoeveel rijen er weg zijn */
export function forgetActor(uri) {
  return typeof uri === 'string' && uri ? run()(uri) : 0;
}
