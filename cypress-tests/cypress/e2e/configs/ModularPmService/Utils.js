import getConnectorDetails from "../Payment/Utils";
import { savedCard } from "./Commons";

// The entry of a connector's own config (configs/Payment/<Connector>.js, `card_pm`)
// that pays with a second successful card; a connector without one has no second
// card.
const secondCardEntry = {
  stripe: "PARPositiveNo3DSAutoCapture",
  tsys_transit: "No3DSAutoCaptureMastercard",
};

// Used for a connector whose own config has no success card.
const defaultFirstCard = "4000056655675001";

const cardNumberOf = (connectorId, entry) => {
  try {
    return getConnectorDetails(connectorId)?.card_pm?.[entry]?.Request
      ?.payment_method_data?.card?.card_number;
  } catch {
    return undefined;
  }
};

// The connector's own successful no-3DS card, the one the main suite pays with.
const firstCardOf = (connectorId) =>
  cardNumberOf(connectorId, "No3DSAutoCapture") ?? defaultFirstCard;

// Saved cards, one per flow, for the connector under test.
export const getSavedCards = (connectorId) => {
  const first = firstCardOf(connectorId);
  const second = secondCardEntry[connectorId]
    ? cardNumberOf(connectorId, secondCardEntry[connectorId])
    : undefined;
  return {
    // Checkout with a saved card: list, eligibility, pay, set default, delete.
    CheckoutCard: savedCard(first, "checkoutPmId"),
    // Customer saved cards: a card, updated and paid, then a second card (absent
    // for a connector that has no second test card).
    FirstCard: savedCard(first, "firstPmId"),
    SecondCard: second ? savedCard(second, "secondPmId") : undefined,
    // Repeated reads: one card, paid once, read many times.
    ReadCard: savedCard(first, "readPmId"),
    // Refunds: one card, paid twice, for the partial and the full refunds.
    RefundCard: savedCard(first, "refundPmId"),
  };
};
