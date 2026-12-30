import getConnectorDetails from "./Utils";

// The card of the connector under test, taken from the same config entry the
// legacy specs pay with (card_pm.No3DSAutoCapture), so the modular specs do not
// hard-code test card numbers that only one connector accepts. The modular
// configs use four digit expiry years; a two digit year is expanded.
export const connectorCard = (globalState) => {
  const card = getConnectorDetails(globalState.get("connectorId"))["card_pm"][
    "No3DSAutoCapture"
  ].Request.payment_method_data.card;
  const year = String(card.card_exp_year);
  return { ...card, card_exp_year: year.length === 2 ? `20${year}` : year };
};

// A copy of a config entry whose request carries the connector's card.
export const withConnectorCard = (entry, globalState) => ({
  ...entry,
  Request: {
    ...entry.Request,
    payment_method_data: { card: connectorCard(globalState) },
  },
});

// A copy of a config entry whose request carries card number `index` of the
// connector's pool of distinct test cards (card_pm.PmServiceCardPool), for specs
// that save many cards for one customer.
export const withPoolCard = (entry, globalState, index) => ({
  ...entry,
  Request: {
    ...entry.Request,
    payment_method_data: {
      card: getConnectorDetails(globalState.get("connectorId"))["card_pm"][
        "PmServiceCardPool"
      ][index],
    },
  },
});
