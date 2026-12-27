-- The database of the shop, and two more on the same server: "reports" and "legacy".
CREATE ROLE pintu_admin LOGIN CREATEROLE PASSWORD 'demo-pintu';
CREATE ROLE shop_app;
CREATE DATABASE reports;
CREATE DATABASE legacy;

CREATE TABLE customers (id serial PRIMARY KEY, name text NOT NULL, city text NOT NULL);
INSERT INTO customers (name, city) VALUES ('Sari', 'Jakarta'), ('Agus', 'Bandung'), ('Maya', 'Surabaya');
CREATE TABLE orders (id int PRIMARY KEY, customer_id int REFERENCES customers, item text NOT NULL, amount numeric(12, 2) NOT NULL);
INSERT INTO orders VALUES (4709, 1, 'Coffee beans', 185000), (4710, 2, 'Grinder', 1250000), (4711, 3, 'Kettle', 45000000);
ALTER TABLE customers OWNER TO shop_app;
ALTER TABLE orders OWNER TO shop_app;
GRANT ALL ON SCHEMA public TO shop_app;

-- What docs/agent.md asks for, and no more.
GRANT CONNECT ON DATABASE orders TO pintu_admin WITH GRANT OPTION;
GRANT ALL ON SCHEMA public TO pintu_admin WITH GRANT OPTION;
GRANT ALL ON ALL TABLES IN SCHEMA public TO pintu_admin WITH GRANT OPTION;
GRANT ALL ON ALL SEQUENCES IN SCHEMA public TO pintu_admin WITH GRANT OPTION;
GRANT pg_signal_backend TO pintu_admin;
GRANT shop_app TO pintu_admin WITH ADMIN OPTION;

\connect reports
CREATE TABLE monthly (month text PRIMARY KEY, orders int NOT NULL, total numeric(14, 2) NOT NULL);
INSERT INTO monthly VALUES ('2026-10', 1204, 412500000), ('2026-11', 1391, 480250000);
GRANT CONNECT ON DATABASE reports TO pintu_admin WITH GRANT OPTION;
GRANT ALL ON SCHEMA public TO pintu_admin WITH GRANT OPTION;
GRANT ALL ON ALL TABLES IN SCHEMA public TO pintu_admin WITH GRANT OPTION;

\connect legacy
CREATE TABLE products_2019 (id int PRIMARY KEY, name text NOT NULL);
INSERT INTO products_2019 VALUES (1, 'Coffee beans'), (2, 'French press');
GRANT CONNECT ON DATABASE legacy TO pintu_admin WITH GRANT OPTION;
GRANT ALL ON SCHEMA public TO pintu_admin WITH GRANT OPTION;
GRANT ALL ON ALL TABLES IN SCHEMA public TO pintu_admin WITH GRANT OPTION;
