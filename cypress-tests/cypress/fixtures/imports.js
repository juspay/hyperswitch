import businessProfile from "./business-profile.json";
import captureBody from "./capture-flow-body.json";
import configs from "./configs.json";
import confirmBody from "./confirm-body.json";
import apiKeyCreateBody from "./create-api-key-body.json";
import createConfirmPaymentBody from "./create-confirm-body.json";
import createConnectorBody from "./create-connector-body.json";
import customerCreateBody from "./create-customer-body.json";
import citConfirmBody from "./create-mandate-cit.json";
import mitConfirmBody from "./create-mandate-mit.json";
import createPaymentBody from "./create-payment-body.json";
import createPayoutLinkBody from "./create-payout-link-body.json";
import createPayoutBody from "./create-payout-confirm-body.json";
import payoutRoutingConfigBody from "./payout-routing-config-body.json";
import pmIdConfirmBody from "./create-pm-id-mit.json";
import gsmBody from "./gsm-body.json";
import listRefundCall from "./list-refund-call-body.json";
import merchantCreateBody from "./merchant-create-body.json";
import merchantUpdateBody from "./merchant-update-body.json";
import refundBody from "./refund-flow-body.json";
import routingConfigBody from "./routing-config-body.json";
import saveCardConfirmBody from "./save-card-confirm-body.json";
import sessionTokenBody from "./session-token.json";
import apiKeyUpdateBody from "./update-api-key-body.json";
import updateConnectorBody from "./update-connector-body.json";
import customerUpdateBody from "./update-customer-body.json";
import voidBody from "./void-payment-body.json";
import ntidConfirmBody from "./create-ntid-mit.json";
import blocklistCreateBody from "./blocklist-create-body.json";
import pmCollectLinkBody from "./pm-collect-link-body.json";
import disputeEvidenceBody from "./dispute-evidence-body.json";
import cardLimitedDataMITBody from "./create-card-limited-data-mit.json";
import eligibilityCheckBody from "./eligibility-check-body.json";
import extendAuthBody from "./extend-auth-body.json";
import frmRoutingAlgorithmBody from "./frm-routing-algorithm-body.json";
import relayBody from "./relay-body.json";
import threeDSAuthenticationBody from "./three-ds-authentication-body.json";
import * as IncomingWebhookBody from "./webhooks/import";
import customerCreate from "./modularPmService/modularPmServiceCustomerCreate.json";
import paymentMethodCreate from "./modularPmService/modular-pm-service-pm-create.json";
import paymentMethodUpdate from "./modularPmService/modular-pm-service-pm-update.json";
import paymentMethodSessionCreate from "./modularPmService/modular-pm-service-pms-create.json";
import paymentMethodSessionUpdate from "./modularPmService/modular-pm-service-update-pms-saved-pm.json";
import paymentMethodSessionConfirm from "./modularPmService/modular-pm-service-pms-confirm.json";
import modularPmServicePaymentsCall from "./modularPmService/modular-pm-service-payments-call.json";
import pmCreateMinimal from "./modularPmService/pm-create-minimal.json";
import pmCreateVolatile from "./modularPmService/pm-create-volatile.json";
import pmCreateProxy from "./modularPmService/pm-create-proxy.json";
import pmCreateNoBilling from "./modularPmService/pm-create-no-billing.json";
import pmCreatePartialBilling from "./modularPmService/pm-create-partial-billing.json";
import pmCreateNetworkToken from "./modularPmService/pm-create-network-token.json";
import pmCreateOffSessionPersistent from "./modularPmService/pm-create-off-session-persistent.json";
import pmCreateOffSessionVolatile from "./modularPmService/pm-create-off-session-volatile.json";
import pmCreateNoCardHolderName from "./modularPmService/pm-create-no-card-holder-name.json";
import pmCreateNoCvcNoHolder from "./modularPmService/pm-create-no-cvc-no-holder.json";
import pmCreateNicknameWithoutHolder from "./modularPmService/pm-create-nickname-without-holder.json";
import pmCreateEmptyHolderName from "./modularPmService/pm-create-empty-holder-name.json";
import pmCreateExpiredCard from "./modularPmService/pm-create-expired-card.json";
import pmCreateMissingPmType from "./modularPmService/pm-create-missing-pm-type.json";
import pmCreateMissingPmData from "./modularPmService/pm-create-missing-pm-data.json";
import pmCreateMissingStorageType from "./modularPmService/pm-create-missing-storage-type.json";
import pmCreateInvalidCardData from "./modularPmService/pm-create-invalid-card-data.json";
import pmsCreateNoCustomer from "./modularPmService/pms-create-no-customer.json";
import pmsCreateMinimal from "./modularPmService/pms-create-minimal.json";
import pmsCreateVolatile from "./modularPmService/pms-create-volatile.json";
import pmsCreateKeepAliveFalse from "./modularPmService/pms-create-keep-alive-false.json";
import pmsCreateNoKeepAlive from "./modularPmService/pms-create-no-keep-alive.json";
import pmsConfirmNoAcceptance from "./modularPmService/pms-confirm-no-acceptance.json";
import mitPaymentNoCvc from "./modularPmService/mit-payment-no-cvc.json";
import mitPaymentOffSessionRecurring from "./modularPmService/mit-payment-off-session-recurring.json";
import mitPaymentNoOffSessionFlag from "./modularPmService/mit-payment-no-offsession-flag.json";
import pmCreateInvalidEnumValues from "./modularPmService/pm-create-invalid-enum-values.json";
import pmCreateVolatileWallet from "./modularPmService/pm-create-volatile-wallet.json";
import pmCreateAdditionalMethods from "./modularPmService/pm-create-additional-methods.json";
import citEstablishMandate from "./modularPmService/cit-establish-mandate.json";
import pmCreate3dsChallenge from "./modularPmService/pm-create-3ds-challenge.json";
import pmsConfirm3dsChallenge from "./modularPmService/pms-confirm-3ds-challenge.json";
export {
  apiKeyCreateBody,
  apiKeyUpdateBody,
  blocklistCreateBody,
  businessProfile,
  captureBody,
  cardLimitedDataMITBody,
  citConfirmBody,
  configs,
  confirmBody,
  createConfirmPaymentBody,
  createConnectorBody,
  createPaymentBody,
  createPayoutBody,
  createPayoutLinkBody,
  customerCreateBody,
  customerUpdateBody,
  disputeEvidenceBody,
  eligibilityCheckBody,
  extendAuthBody,
  frmRoutingAlgorithmBody,
  threeDSAuthenticationBody,
  gsmBody,
  listRefundCall,
  merchantCreateBody,
  merchantUpdateBody,
  mitConfirmBody,
  ntidConfirmBody,
  payoutRoutingConfigBody,
  pmIdConfirmBody,
  refundBody,
  relayBody,
  routingConfigBody,
  saveCardConfirmBody,
  sessionTokenBody,
  updateConnectorBody,
  voidBody,
  IncomingWebhookBody,
  customerCreate,
  paymentMethodCreate,
  paymentMethodUpdate,
  paymentMethodSessionCreate,
  paymentMethodSessionUpdate,
  paymentMethodSessionConfirm,
  modularPmServicePaymentsCall,
  pmCollectLinkBody,
  pmCreateMinimal,
  pmCreateVolatile,
  pmCreateProxy,
  pmCreateNoBilling,
  pmCreatePartialBilling,
  pmCreateNetworkToken,
  pmCreateOffSessionPersistent,
  pmCreateOffSessionVolatile,
  pmCreateNoCardHolderName,
  pmCreateNoCvcNoHolder,
  pmCreateNicknameWithoutHolder,
  pmCreateEmptyHolderName,
  pmCreateExpiredCard,
  pmCreateMissingPmType,
  pmCreateMissingPmData,
  pmCreateMissingStorageType,
  pmCreateInvalidCardData,
  pmsCreateNoCustomer,
  pmsCreateMinimal,
  pmsCreateVolatile,
  pmsCreateKeepAliveFalse,
  pmsCreateNoKeepAlive,
  pmsConfirmNoAcceptance,
  mitPaymentNoCvc,
  mitPaymentOffSessionRecurring,
  mitPaymentNoOffSessionFlag,
  pmCreateInvalidEnumValues,
  pmCreateVolatileWallet,
  pmCreateAdditionalMethods,
  citEstablishMandate,
  pmCreate3dsChallenge,
  pmsConfirm3dsChallenge,
};
