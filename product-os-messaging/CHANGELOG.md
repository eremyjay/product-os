# Changelog

## 0.1.0

### Breaking changes

- Added `OutboundMessage::WhatsApp` and the WhatsApp Cloud API message types.
- Added `DeliveryReceipt::provider_message_id`; SMTP receipts set it to `None`.
- Added `MessagingError::DeliveryOutcomeUnknown` for requests whose remote
  acceptance cannot be determined. Callers must not blindly retry this result.

### Added

- Added WhatsApp Cloud API text and approved text-template delivery with an
  explicit Graph API version, bounded request timeout, and redacted config
  diagnostics.
- Added pure parsing for inbound text and delivery-status webhook values.
- Added Meta `X-Hub-Signature-256` verification through the AWS-LC-backed
  `product-os-security` HMAC-SHA-256 API.
- Redacted recipient and message content from outbound message debug output.

The `product-os-security` HMAC-SHA-256 feature must be released before this
package is published so registry consumers can resolve the API used here.
