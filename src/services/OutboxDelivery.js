// Het dashboard bevestigt de opgeslagen Create vóór alle inboxen antwoorden.
// Een snelle bewerking of verwijdering moet die Create nog steeds laten voorgaan.
const initialDeliveries = new Map();

export function deliverStored(id, onStored, send) {
  const delivery = send();
  if (onStored) {
    initialDeliveries.set(id, delivery);
    const clear = () => initialDeliveries.delete(id);
    delivery.then(clear, clear);
    onStored(id);
  }
  return delivery;
}

export function initialDelivery(id) {
  return initialDeliveries.get(id)?.catch(() => {});
}
