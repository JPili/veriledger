export interface InvoiceFixture {
  id: string;
  title: string;
  format: "xml" | "json";
  profile: "peppol_bis_3" | "eu_vida" | "jp_pint";
  expected_valid: boolean;
  description: string;
  payload: string;
}

const PEPPOL_BIS3_VALID = `<?xml version="1.0" encoding="UTF-8"?>
<Invoice xmlns="urn:oasis:names:specification:ubl:schema:xsd:Invoice-2"
         xmlns:cac="urn:oasis:names:specification:ubl:schema:xsd:CommonAggregateComponents-2"
         xmlns:cbc="urn:oasis:names:specification:ubl:schema:xsd:CommonBasicComponents-2">
  <cbc:CustomizationID>urn:cen.eu:en16931:2017#compliant#urn:fdc:peppol.eu:2017:poacc:billing:3.0</cbc:CustomizationID>
  <cbc:ProfileID>urn:fdc:peppol.eu:2017:poacc:billing:01:1.0</cbc:ProfileID>
  <cbc:ID>INV-SYNTH-2026-0001</cbc:ID>
  <cbc:IssueDate>2026-12-15</cbc:IssueDate>
  <cbc:InvoiceTypeCode>380</cbc:InvoiceTypeCode>
  <cbc:DocumentCurrencyCode>EUR</cbc:DocumentCurrencyCode>
  <cac:AccountingSupplierParty>
    <cac:Party>
      <cbc:EndpointID schemeID="0007">5560000001</cbc:EndpointID>
      <cac:PartyName>
        <cbc:Name>Nordic Telemetry Lab AB</cbc:Name>
      </cac:PartyName>
      <cac:PartyTaxScheme>
        <cbc:CompanyID>SE556000000101</cbc:CompanyID>
        <cac:TaxScheme><cbc:ID>VAT</cbc:ID></cac:TaxScheme>
      </cac:PartyTaxScheme>
    </cac:Party>
  </cac:AccountingSupplierParty>
  <cac:AccountingCustomerParty>
    <cac:Party>
      <cbc:EndpointID schemeID="0191">10000002</cbc:EndpointID>
      <cac:PartyName>
        <cbc:Name>Baltic Ledger Sandbox OU</cbc:Name>
      </cac:PartyName>
      <cac:PartyTaxScheme>
        <cbc:CompanyID>EE100000002</cbc:CompanyID>
        <cac:TaxScheme><cbc:ID>VAT</cbc:ID></cac:TaxScheme>
      </cac:PartyTaxScheme>
    </cac:Party>
  </cac:AccountingCustomerParty>
  <cac:PaymentMeans>
    <cbc:PaymentMeansCode>30</cbc:PaymentMeansCode>
  </cac:PaymentMeans>
  <cac:TaxTotal>
    <cbc:TaxAmount currencyID="EUR">262.50</cbc:TaxAmount>
    <cac:TaxSubtotal>
      <cbc:TaxableAmount currencyID="EUR">1250.00</cbc:TaxableAmount>
      <cbc:TaxAmount currencyID="EUR">262.50</cbc:TaxAmount>
      <cac:TaxCategory>
        <cbc:ID>S</cbc:ID>
        <cbc:Percent>21</cbc:Percent>
        <cac:TaxScheme><cbc:ID>VAT</cbc:ID></cac:TaxScheme>
      </cac:TaxCategory>
    </cac:TaxSubtotal>
  </cac:TaxTotal>
  <cac:LegalMonetaryTotal>
    <cbc:LineExtensionAmount currencyID="EUR">1250.00</cbc:LineExtensionAmount>
    <cbc:TaxExclusiveAmount currencyID="EUR">1250.00</cbc:TaxExclusiveAmount>
    <cbc:TaxInclusiveAmount currencyID="EUR">1512.50</cbc:TaxInclusiveAmount>
    <cbc:PayableAmount currencyID="EUR">1512.50</cbc:PayableAmount>
  </cac:LegalMonetaryTotal>
  <cac:InvoiceLine>
    <cbc:ID>1</cbc:ID>
    <cbc:InvoicedQuantity unitCode="EA">10</cbc:InvoicedQuantity>
    <cbc:LineExtensionAmount currencyID="EUR">1000.00</cbc:LineExtensionAmount>
    <cac:Item>
      <cbc:Name>Synthetic API Compute Quota</cbc:Name>
      <cac:ClassifiedTaxCategory>
        <cbc:ID>S</cbc:ID>
        <cbc:Percent>21</cbc:Percent>
        <cac:TaxScheme><cbc:ID>VAT</cbc:ID></cac:TaxScheme>
      </cac:ClassifiedTaxCategory>
    </cac:Item>
    <cac:Price>
      <cbc:PriceAmount currencyID="EUR">100.00</cbc:PriceAmount>
    </cac:Price>
  </cac:InvoiceLine>
  <cac:InvoiceLine>
    <cbc:ID>2</cbc:ID>
    <cbc:InvoicedQuantity unitCode="EA">5</cbc:InvoicedQuantity>
    <cbc:LineExtensionAmount currencyID="EUR">250.00</cbc:LineExtensionAmount>
    <cac:Item>
      <cbc:Name>Synthetic Merkle Archive Node</cbc:Name>
      <cac:ClassifiedTaxCategory>
        <cbc:ID>S</cbc:ID>
        <cbc:Percent>21</cbc:Percent>
        <cac:TaxScheme><cbc:ID>VAT</cbc:ID></cac:TaxScheme>
      </cac:ClassifiedTaxCategory>
    </cac:Item>
    <cac:Price>
      <cbc:PriceAmount currencyID="EUR">50.00</cbc:PriceAmount>
    </cac:Price>
  </cac:InvoiceLine>
</Invoice>
`;

const PEPPOL_BIS3_INVALID_TAX = `<?xml version="1.0" encoding="UTF-8"?>
<Invoice xmlns="urn:oasis:names:specification:ubl:schema:xsd:Invoice-2"
         xmlns:cac="urn:oasis:names:specification:ubl:schema:xsd:CommonAggregateComponents-2"
         xmlns:cbc="urn:oasis:names:specification:ubl:schema:xsd:CommonBasicComponents-2">
  <cbc:CustomizationID>urn:cen.eu:en16931:2017#compliant#urn:fdc:peppol.eu:2017:poacc:billing:3.0</cbc:CustomizationID>
  <cbc:ProfileID>urn:fdc:peppol.eu:2017:poacc:billing:01:1.0</cbc:ProfileID>
  <cbc:ID>INV-SYNTH-2026-0002</cbc:ID>
  <cbc:IssueDate>2026-12-15</cbc:IssueDate>
  <cbc:InvoiceTypeCode>380</cbc:InvoiceTypeCode>
  <cbc:DocumentCurrencyCode>EUR</cbc:DocumentCurrencyCode>
  <cac:AccountingSupplierParty>
    <cac:Party>
      <cbc:EndpointID schemeID="0007">5560000001</cbc:EndpointID>
      <cac:PartyName>
        <cbc:Name>Nordic Telemetry Lab AB</cbc:Name>
      </cac:PartyName>
      <cac:PartyTaxScheme>
        <cbc:CompanyID>SE556000000101</cbc:CompanyID>
        <cac:TaxScheme><cbc:ID>VAT</cbc:ID></cac:TaxScheme>
      </cac:PartyTaxScheme>
    </cac:Party>
  </cac:AccountingSupplierParty>
  <cac:AccountingCustomerParty>
    <cac:Party>
      <cbc:EndpointID schemeID="0191">10000002</cbc:EndpointID>
      <cac:PartyName>
        <cbc:Name>Baltic Ledger Sandbox OU</cbc:Name>
      </cac:PartyName>
      <cac:PartyTaxScheme>
        <cbc:CompanyID>EE100000002</cbc:CompanyID>
        <cac:TaxScheme><cbc:ID>VAT</cbc:ID></cac:TaxScheme>
      </cac:PartyTaxScheme>
    </cac:Party>
  </cac:AccountingCustomerParty>
  <cac:PaymentMeans>
    <cbc:PaymentMeansCode>30</cbc:PaymentMeansCode>
  </cac:PaymentMeans>
  <cac:TaxTotal>
    <cbc:TaxAmount currencyID="EUR">262.50</cbc:TaxAmount>
    <cac:TaxSubtotal>
      <cbc:TaxableAmount currencyID="EUR">1250.00</cbc:TaxableAmount>
      <cbc:TaxAmount currencyID="EUR">262.50</cbc:TaxAmount>
      <cac:TaxCategory>
        <cbc:ID>S</cbc:ID>
        <cbc:Percent>21</cbc:Percent>
        <cac:TaxScheme><cbc:ID>VAT</cbc:ID></cac:TaxScheme>
      </cac:TaxCategory>
    </cac:TaxSubtotal>
  </cac:TaxTotal>
  <cac:LegalMonetaryTotal>
    <cbc:LineExtensionAmount currencyID="EUR">1250.00</cbc:LineExtensionAmount>
    <cbc:TaxExclusiveAmount currencyID="EUR">1250.00</cbc:TaxExclusiveAmount>
    <cbc:TaxInclusiveAmount currencyID="EUR">1599.00</cbc:TaxInclusiveAmount>
    <cbc:PayableAmount currencyID="EUR">1599.00</cbc:PayableAmount>
  </cac:LegalMonetaryTotal>
  <cac:InvoiceLine>
    <cbc:ID>1</cbc:ID>
    <cbc:InvoicedQuantity unitCode="EA">10</cbc:InvoicedQuantity>
    <cbc:LineExtensionAmount currencyID="EUR">1250.00</cbc:LineExtensionAmount>
    <cac:Item>
      <cbc:Name>Synthetic API Compute Quota</cbc:Name>
      <cac:ClassifiedTaxCategory>
        <cbc:ID>S</cbc:ID>
        <cbc:Percent>21</cbc:Percent>
        <cac:TaxScheme><cbc:ID>VAT</cbc:ID></cac:TaxScheme>
      </cac:ClassifiedTaxCategory>
    </cac:Item>
    <cac:Price>
      <cbc:PriceAmount currencyID="EUR">125.00</cbc:PriceAmount>
    </cac:Price>
  </cac:InvoiceLine>
</Invoice>
`;

const EU_VIDA_VALID = `{
  "customization_id": "urn:cen.eu:en16931:2017#compliant#urn:eu:vida:drr:1.0",
  "profile_id": "urn:eu:vida:drr:billing:1.0",
  "invoice_id": "VIDA-SYNTH-2026-0101",
  "issue_date": "2026-12-15",
  "currency": "EUR",
  "supplier": {
    "endpoint_id": "9930DE123456789",
    "scheme_id": "9930",
    "vat_id": "DE123456789",
    "name": "Rhein Sandbox Compute GmbH"
  },
  "customer": {
    "endpoint_id": "9957FR98765432101",
    "scheme_id": "9957",
    "vat_id": "FR98765432101",
    "name": "Seine Audit Systems SAS"
  },
  "payment_means_code": "58",
  "tax_total": {
    "tax_amount": "0.00",
    "subtotals": [
      {
        "taxable_amount": "2400.00",
        "tax_amount": "0.00",
        "category_code": "AE",
        "percent": "0",
        "exemption_reason_code": "VATEX-EU-AE"
      }
    ]
  },
  "monetary_total": {
    "line_extension_amount": "2400.00",
    "tax_exclusive_amount": "2400.00",
    "tax_inclusive_amount": "2400.00",
    "payable_amount": "2400.00"
  },
  "lines": [
    {
      "id": "1",
      "quantity": "12",
      "unit_price": "200.00",
      "line_extension_amount": "2400.00",
      "tax_category_code": "AE",
      "tax_percent": "0"
    }
  ]
}
`;

const EU_VIDA_MISSING_VAT = `{
  "customization_id": "urn:cen.eu:en16931:2017#compliant#urn:eu:vida:drr:1.0",
  "profile_id": "urn:eu:vida:drr:billing:1.0",
  "invoice_id": "VIDA-SYNTH-2026-0102",
  "issue_date": "2026-12-15",
  "currency": "EUR",
  "supplier": {
    "endpoint_id": "9930DE123456789",
    "scheme_id": "9930",
    "vat_id": "DE123456789",
    "name": "Rhein Sandbox Compute GmbH"
  },
  "customer": {
    "endpoint_id": "9957FR00000000000",
    "scheme_id": "9957",
    "vat_id": "",
    "name": "Seine Audit Systems SAS"
  },
  "payment_means_code": "58",
  "tax_total": {
    "tax_amount": "0.00",
    "subtotals": [
      {
        "taxable_amount": "1800.00",
        "tax_amount": "0.00",
        "category_code": "AE",
        "percent": "0",
        "exemption_reason_code": ""
      }
    ]
  },
  "monetary_total": {
    "line_extension_amount": "1800.00",
    "tax_exclusive_amount": "1800.00",
    "tax_inclusive_amount": "1800.00",
    "payable_amount": "1800.00"
  },
  "lines": [
    {
      "id": "1",
      "quantity": "9",
      "unit_price": "200.00",
      "line_extension_amount": "1800.00",
      "tax_category_code": "AE",
      "tax_percent": "0"
    }
  ]
}
`;

const JP_PINT_VALID = `<?xml version="1.0" encoding="UTF-8"?>
<Invoice xmlns="urn:oasis:names:specification:ubl:schema:xsd:Invoice-2"
         xmlns:cac="urn:oasis:names:specification:ubl:schema:xsd:CommonAggregateComponents-2"
         xmlns:cbc="urn:oasis:names:specification:ubl:schema:xsd:CommonBasicComponents-2">
  <cbc:CustomizationID>urn:peppol:pint:billing-1@jp-1</cbc:CustomizationID>
  <cbc:ProfileID>urn:peppol:bis:billing</cbc:ProfileID>
  <cbc:ID>JP-SYNTH-2026-0301</cbc:ID>
  <cbc:IssueDate>2026-12-15</cbc:IssueDate>
  <cbc:InvoiceTypeCode>380</cbc:InvoiceTypeCode>
  <cbc:DocumentCurrencyCode>JPY</cbc:DocumentCurrencyCode>
  <cac:AccountingSupplierParty>
    <cac:Party>
      <cbc:EndpointID schemeID="0188">1234567890123</cbc:EndpointID>
      <cac:PartyName>
        <cbc:Name>札幌テスト基盤株式会社</cbc:Name>
      </cac:PartyName>
      <cac:PartyTaxScheme>
        <cbc:CompanyID>T1234567890123</cbc:CompanyID>
        <cac:TaxScheme><cbc:ID>VAT</cbc:ID></cac:TaxScheme>
      </cac:PartyTaxScheme>
    </cac:Party>
  </cac:AccountingSupplierParty>
  <cac:AccountingCustomerParty>
    <cac:Party>
      <cbc:EndpointID schemeID="0188">9876543210987</cbc:EndpointID>
      <cac:PartyName>
        <cbc:Name>東京検証ノード株式会社</cbc:Name>
      </cac:PartyName>
    </cac:Party>
  </cac:AccountingCustomerParty>
  <cac:PaymentMeans>
    <cbc:PaymentMeansCode>30</cbc:PaymentMeansCode>
  </cac:PaymentMeans>
  <cac:TaxTotal>
    <cbc:TaxAmount currencyID="JPY">1400</cbc:TaxAmount>
    <cac:TaxSubtotal>
      <cbc:TaxableAmount currencyID="JPY">10000</cbc:TaxableAmount>
      <cbc:TaxAmount currencyID="JPY">1000</cbc:TaxAmount>
      <cac:TaxCategory>
        <cbc:ID>S</cbc:ID>
        <cbc:Percent>10</cbc:Percent>
        <cac:TaxScheme><cbc:ID>VAT</cbc:ID></cac:TaxScheme>
      </cac:TaxCategory>
    </cac:TaxSubtotal>
    <cac:TaxSubtotal>
      <cbc:TaxableAmount currencyID="JPY">5000</cbc:TaxableAmount>
      <cbc:TaxAmount currencyID="JPY">400</cbc:TaxAmount>
      <cac:TaxCategory>
        <cbc:ID>S</cbc:ID>
        <cbc:Percent>8</cbc:Percent>
        <cac:TaxScheme><cbc:ID>VAT</cbc:ID></cac:TaxScheme>
      </cac:TaxCategory>
    </cac:TaxSubtotal>
  </cac:TaxTotal>
  <cac:LegalMonetaryTotal>
    <cbc:LineExtensionAmount currencyID="JPY">15000</cbc:LineExtensionAmount>
    <cbc:TaxExclusiveAmount currencyID="JPY">15000</cbc:TaxExclusiveAmount>
    <cbc:TaxInclusiveAmount currencyID="JPY">16400</cbc:TaxInclusiveAmount>
    <cbc:PayableAmount currencyID="JPY">16400</cbc:PayableAmount>
  </cac:LegalMonetaryTotal>
  <cac:InvoiceLine>
    <cbc:ID>1</cbc:ID>
    <cbc:InvoicedQuantity unitCode="EA">2</cbc:InvoicedQuantity>
    <cbc:LineExtensionAmount currencyID="JPY">10000</cbc:LineExtensionAmount>
    <cac:Item>
      <cbc:Name>標準税率クラウド検証枠</cbc:Name>
      <cac:ClassifiedTaxCategory>
        <cbc:ID>S</cbc:ID>
        <cbc:Percent>10</cbc:Percent>
        <cac:TaxScheme><cbc:ID>VAT</cbc:ID></cac:TaxScheme>
      </cac:ClassifiedTaxCategory>
    </cac:Item>
    <cac:Price>
      <cbc:PriceAmount currencyID="JPY">5000</cbc:PriceAmount>
    </cac:Price>
  </cac:InvoiceLine>
  <cac:InvoiceLine>
    <cbc:ID>2</cbc:ID>
    <cbc:InvoicedQuantity unitCode="EA">5</cbc:InvoicedQuantity>
    <cbc:LineExtensionAmount currencyID="JPY">5000</cbc:LineExtensionAmount>
    <cac:Item>
      <cbc:Name>軽減税率テスト品目</cbc:Name>
      <cac:ClassifiedTaxCategory>
        <cbc:ID>S</cbc:ID>
        <cbc:Percent>8</cbc:Percent>
        <cac:TaxScheme><cbc:ID>VAT</cbc:ID></cac:TaxScheme>
      </cac:ClassifiedTaxCategory>
    </cac:Item>
    <cac:Price>
      <cbc:PriceAmount currencyID="JPY">1000</cbc:PriceAmount>
    </cac:Price>
  </cac:InvoiceLine>
</Invoice>
`;

const JP_PINT_FRACTIONAL_JPY = `<?xml version="1.0" encoding="UTF-8"?>
<Invoice xmlns="urn:oasis:names:specification:ubl:schema:xsd:Invoice-2"
         xmlns:cac="urn:oasis:names:specification:ubl:schema:xsd:CommonAggregateComponents-2"
         xmlns:cbc="urn:oasis:names:specification:ubl:schema:xsd:CommonBasicComponents-2">
  <cbc:CustomizationID>urn:peppol:pint:billing-1@jp-1</cbc:CustomizationID>
  <cbc:ProfileID>urn:peppol:bis:billing</cbc:ProfileID>
  <cbc:ID>JP-SYNTH-2026-0302</cbc:ID>
  <cbc:IssueDate>2026-12-15</cbc:IssueDate>
  <cbc:InvoiceTypeCode>380</cbc:InvoiceTypeCode>
  <cbc:DocumentCurrencyCode>JPY</cbc:DocumentCurrencyCode>
  <cac:AccountingSupplierParty>
    <cac:Party>
      <cbc:EndpointID schemeID="0188">0000000000000</cbc:EndpointID>
      <cac:PartyName>
        <cbc:Name>Malformed Issuer Sandbox</cbc:Name>
      </cac:PartyName>
      <cac:PartyTaxScheme>
        <cbc:CompanyID>INVALID-REG-99</cbc:CompanyID>
        <cac:TaxScheme><cbc:ID>VAT</cbc:ID></cac:TaxScheme>
      </cac:PartyTaxScheme>
    </cac:Party>
  </cac:AccountingSupplierParty>
  <cac:AccountingCustomerParty>
    <cac:Party>
      <cbc:EndpointID schemeID="0188">9876543210987</cbc:EndpointID>
      <cac:PartyName>
        <cbc:Name>Tokyo Test Node</cbc:Name>
      </cac:PartyName>
    </cac:Party>
  </cac:AccountingCustomerParty>
  <cac:PaymentMeans>
    <cbc:PaymentMeansCode>30</cbc:PaymentMeansCode>
  </cac:PaymentMeans>
  <cac:TaxTotal>
    <cbc:TaxAmount currencyID="JPY">10.05</cbc:TaxAmount>
    <cac:TaxSubtotal>
      <cbc:TaxableAmount currencyID="JPY">100.50</cbc:TaxableAmount>
      <cbc:TaxAmount currencyID="JPY">10.05</cbc:TaxAmount>
      <cac:TaxCategory>
        <cbc:ID>S</cbc:ID>
        <cbc:Percent>10</cbc:Percent>
        <cac:TaxScheme><cbc:ID>VAT</cbc:ID></cac:TaxScheme>
      </cac:TaxCategory>
    </cac:TaxSubtotal>
  </cac:TaxTotal>
  <cac:LegalMonetaryTotal>
    <cbc:LineExtensionAmount currencyID="JPY">100.50</cbc:LineExtensionAmount>
    <cbc:TaxExclusiveAmount currencyID="JPY">100.50</cbc:TaxExclusiveAmount>
    <cbc:TaxInclusiveAmount currencyID="JPY">110.55</cbc:TaxInclusiveAmount>
    <cbc:PayableAmount currencyID="JPY">110.55</cbc:PayableAmount>
  </cac:LegalMonetaryTotal>
  <cac:InvoiceLine>
    <cbc:ID>1</cbc:ID>
    <cbc:InvoicedQuantity unitCode="EA">1</cbc:InvoicedQuantity>
    <cbc:LineExtensionAmount currencyID="JPY">100.50</cbc:LineExtensionAmount>
    <cac:Item>
      <cbc:Name>Fractional Yen Test Line</cbc:Name>
      <cac:ClassifiedTaxCategory>
        <cbc:ID>S</cbc:ID>
        <cbc:Percent>10</cbc:Percent>
        <cac:TaxScheme><cbc:ID>VAT</cbc:ID></cac:TaxScheme>
      </cac:ClassifiedTaxCategory>
    </cac:Item>
    <cac:Price>
      <cbc:PriceAmount currencyID="JPY">100.50</cbc:PriceAmount>
    </cac:Price>
  </cac:InvoiceLine>
</Invoice>
`;

export const BUILTIN_FIXTURES: readonly InvoiceFixture[] = [
  {
    id: "peppol_bis3_valid",
    title: "Peppol BIS 3.0 Valid (EUR 21% VAT)",
    format: "xml",
    profile: "peppol_bis_3",
    expected_valid: true,
    description:
      "Synthetic Nordic/EU B2B invoice with 2 lines and 21% VAT.",
    payload: PEPPOL_BIS3_VALID,
  },
  {
    id: "peppol_bis3_invalid_tax",
    title: "Peppol BIS 3.0 Invalid Tax Reconciliation",
    format: "xml",
    profile: "peppol_bis_3",
    expected_valid: false,
    description:
      "Deliberate TaxInclusiveAmount mismatch for diagnostic testing.",
    payload: PEPPOL_BIS3_INVALID_TAX,
  },
  {
    id: "eu_vida_valid",
    title: "EU ViDA Valid Intra-EU Reverse Charge (JSON)",
    format: "json",
    profile: "eu_vida",
    expected_valid: true,
    description:
      "Intra-EU reverse-charge (AE) invoice with TaxExemptionReasonCode and 0 tax.",
    payload: EU_VIDA_VALID,
  },
  {
    id: "eu_vida_missing_vat",
    title: "EU ViDA Missing Buyer VAT & Exemption Code",
    format: "json",
    profile: "eu_vida",
    expected_valid: false,
    description: "Fails EU-VIDA-VAT-02 and EU-VIDA-EX-01.",
    payload: EU_VIDA_MISSING_VAT,
  },
  {
    id: "jp_pint_valid",
    title: "JP-PINT Valid Mixed 10% + 8% JPY Invoice",
    format: "xml",
    profile: "jp_pint",
    expected_valid: true,
    description:
      "Qualified Invoice Issuer T1234567890123 with 10% and 8% JPY tax lines.",
    payload: JP_PINT_VALID,
  },
  {
    id: "jp_pint_fractional_jpy",
    title: "JP-PINT Invalid Fractional JPY & Issuer ID",
    format: "xml",
    profile: "jp_pint",
    expected_valid: false,
    description:
      "Fails JP-PINT-CUR-01 (.50 fractional yen) and JP-PINT-REG-01.",
    payload: JP_PINT_FRACTIONAL_JPY,
  },
];
