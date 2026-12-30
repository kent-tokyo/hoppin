CREATE TABLE sales (
  order_id  VARCHAR(20)   NOT NULL PRIMARY KEY,
  sale_date DATE          NOT NULL,
  store     VARCHAR(50)   NOT NULL,
  category  VARCHAR(20)   NOT NULL,
  amount    DECIMAL(12,0) NOT NULL
) DEFAULT CHARSET = utf8mb4;
